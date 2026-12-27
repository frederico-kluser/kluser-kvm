//! A captura: as imagens que o compositor entrega pelo PipeWire.

use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gst::prelude::*;
use gst_video::VideoOrientationMethod as Turned;
use kkvm_media_linux::clock;

use super::{Scene, make};
use crate::flow::Shot;
use crate::pace::NOMINAL;

/// Uma imagem que diz ter mais do que isto traz o relógio errado.
const OLDEST: Duration = Duration::from_millis(500);

/// As formas de cor em que um compositor guarda uma tela.
const FORMATS: [&str; 12] = [
    "BGRx",
    "RGBx",
    "BGRA",
    "RGBA",
    "xRGB",
    "xBGR",
    "ARGB",
    "ABGR",
    "BGR",
    "RGB",
    "BGR10A2_LE",
    "RGB10A2_LE",
];

/// Como uma imagem está guardada.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Shape {
    pub(super) caps: gst::Caps,
    /// O que fazer com ela para o monitor ficar de pé.
    pub(super) turned: Turned,
}

impl Shape {
    pub(super) fn new(caps: &gst::CapsRef, turned: Turned) -> Self {
        let mut caps = caps.to_owned();
        // A tela não tem uma cadência fixa. Dizer sempre a mesma evita reabrir o codificador por causa dela.
        for structure in caps.make_mut().iter_mut() {
            structure.remove_field("max-framerate");
            structure.set("framerate", gst::Fraction::new(NOMINAL as i32, 1));
        }
        Self { caps, turned }
    }

    /// Em pixels, com o monitor já de pé.
    pub(super) fn size(&self) -> Option<(u32, u32)> {
        let structure = self.caps.structure(0)?;
        let side = |name| structure.get::<i32>(name).ok()?.try_into().ok();
        let (width, height) = (side("width")?, side("height")?);
        Some(match self.turned {
            Turned::_90r | Turned::_90l | Turned::UlLr | Turned::UrLl => (height, width),
            _ => (width, height),
        })
    }

    /// Se a imagem ficou na memória da placa de vídeo.
    pub(super) fn is_on_card(&self) -> bool {
        self.caps
            .features(0)
            .is_some_and(|features| features.contains("memory:DMABuf"))
    }
}

/// Uma imagem da tela.
#[derive(Clone, Debug)]
pub(super) struct Image {
    pub(super) buffer: gst::Buffer,
    pub(super) shape: Shape,
}

/// O que pedir ao compositor: imagens na memória comum, que todos entregam, e antes delas as de `card`.
pub(super) fn offer(card: Option<gst::Caps>) -> gst::Caps {
    let any = gst::IntRange::new(1, i32::MAX);
    let slow = gst::Fraction::new(0, 1);
    let rates = gst::FractionRange::new(slow, gst::Fraction::new(i32::MAX, 1));
    let most = gst::FractionRange::new(
        gst::Fraction::new(1, 1),
        gst::Fraction::new(NOMINAL as i32, 1),
    );
    let memory = gst::Caps::builder("video/x-raw")
        .field("format", gst::List::new(FORMATS))
        .field("width", any)
        .field("height", any)
        .build();
    let mut plain = card.unwrap_or_else(gst::Caps::new_empty);
    plain.merge(memory);
    for structure in plain.make_mut().iter_mut() {
        structure.set("framerate", rates);
    }
    let mut offer = plain.clone();
    for structure in offer.make_mut().iter_mut() {
        structure.set("max-framerate", most);
    }
    // Uma saída sem cadência conhecida faz alguns compositores anunciarem uma que não cruza com nenhuma.
    offer.make_mut().append(plain);
    offer
}

/// A captura de um nó. Descartar encerra.
pub(super) struct Source {
    _scene: Scene,
}

impl Source {
    /// Abre a captura. `show` recebe cada imagem, e `broken` é chamada se ela falhar.
    pub(super) fn open(
        remote: &OwnedFd,
        serial: u64,
        offer: &gst::Caps,
        mut show: impl FnMut(Shot<Image>) + Send + 'static,
        broken: impl Fn() + Send + Sync + 'static,
    ) -> Option<Self> {
        let source = make(
            "pipewiresrc",
            &[
                ("client-name", "kluser-kvm"),
                // A perda do nó tem outro aviso, e este também sairia em cada mudança de tamanho.
                ("on-disconnect", "none"),
                // Uma na mão, uma sendo convertida e as outras com o compositor.
                ("min-buffers", "4"),
            ],
        )?;
        source.set_property("fd", remote.as_raw_fd());
        source.set_property("target-object", serial.to_string());
        // Se o escolhido some, o gerenciador de sessão não pode ligar a captura a outra fonte.
        let policy = gst::Structure::builder("props")
            .field("node.dont-fallback", "true")
            .field("node.dont-reconnect", "true")
            .field("node.dont-move", "true");
        source.set_property("stream-properties", policy.build());

        let turned = Arc::new(Mutex::new(Turned::Identity));
        let now = turned.clone();
        let take = move |sink: &gst_app::AppSink| {
            let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
            let turned = *now.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(shot) = read(&sample, turned) {
                show(shot);
            }
            Ok(gst::FlowSuccess::Ok)
        };
        let sink = gst_app::AppSink::builder()
            .caps(offer)
            .sync(false)
            .max_buffers(1)
            .drop(true)
            .enable_last_sample(false)
            .callbacks(
                gst_app::AppSinkCallbacks::builder()
                    .new_sample(take)
                    .build(),
            )
            .build();
        // A rotação chega à parte, antes da primeira imagem com ela.
        sink.static_pad("sink")?
            .add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
                if let Some(event) = info.event()
                    && let gst::EventView::Tag(tag) = event.view()
                    && let Some(new) = Turned::from_tag(tag.tag())
                {
                    *turned.lock().unwrap_or_else(PoisonError::into_inner) = new;
                }
                gst::PadProbeReturn::Ok
            });

        let scene = Scene::new(broken)?;
        let elements = [&source, sink.upcast_ref()];
        scene.0.add_many(elements).ok()?;
        gst::Element::link_many(elements).ok()?;
        scene.0.set_state(gst::State::Playing).ok()?;
        Some(Self { _scene: scene })
    }
}

/// A imagem de uma amostra. Uma que o compositor marcou como estragada não serve.
fn read(sample: &gst::Sample, turned: Turned) -> Option<Shot<Image>> {
    let came = Instant::now();
    let buffer = sample.buffer_owned()?;
    if buffer.flags().contains(gst::BufferFlags::CORRUPTED) {
        return None;
    }
    let shape = Shape::new(sample.caps()?, turned);
    // O compositor diz quando a imagem ficou pronta, no mesmo relógio que o nosso.
    let at = buffer.pts().map(|pts| clock::to_instant(pts.nseconds()));
    let at = at.filter(|at| came.saturating_duration_since(*at) < OLDEST);
    Some(Shot {
        size: shape.size()?,
        at: at.map_or(came, |at| at.min(came)),
        came,
        image: Image { buffer, shape },
    })
}
