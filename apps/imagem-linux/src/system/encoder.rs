//! Conversão e compressão.

use std::time::Duration;

use gst::prelude::*;
use gst_video::UpstreamForceKeyUnitEvent;
use kkvm_media::{Format, Quality};

use super::line::Line;
use super::{Scene, make, set};
use crate::nal::{Frame, Tidy};
use crate::pace::{NOMINAL, is_worth, nominal};

/// Um codificador que demora tanto travou. O primeiro quadro inclui preparar a placa de vídeo.
const PATIENCE: Duration = Duration::from_secs(1);

/// Quantos bits o codificador pode gastar de uma vez, em tempo da taxa pedida. Pouco, para um quadro inteiro não
/// levar muito mais tempo na rede do que os outros.
const BURST: u32 = 100;

/// Codificadores, do preferido ao último.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// VA-API, da Intel e da AMD.
    Va,
    /// O circuito de baixo consumo da VA-API, o único em algumas placas da Intel.
    VaLow,
    /// NVENC, da NVIDIA.
    Nv,
    X264,
    OpenH264,
    Vp8,
}

/// Como usar um codificador.
struct Recipe {
    element: &'static str,
    /// Formato da imagem que ele recebe.
    input: &'static str,
    options: &'static [(&'static str, &'static str)],
}

impl Kind {
    /// Os que servem para um formato.
    pub(super) const fn all(format: Format) -> &'static [Self] {
        match format {
            Format::H264 => &[Self::Va, Self::VaLow, Self::Nv, Self::X264, Self::OpenH264],
            Format::Vp8 => &[Self::Vp8],
        }
    }

    /// Se a conversão e a compressão acontecem na memória da placa.
    pub(super) const fn is_va(self) -> bool {
        matches!(self, Self::Va | Self::VaLow)
    }

    pub(super) const fn name(self) -> &'static str {
        self.recipe().element
    }

    /// Nenhum deles usa quadros fora de ordem, olha quadros à frente ou faz um quadro inteiro por conta própria.
    const fn recipe(self) -> Recipe {
        const VA: &[(&str, &str)] = &[
            ("rate-control", "cbr"),
            ("b-frames", "0"),
            ("ref-frames", "1"),
            // O maior que ele aceita: 17 segundos a 60 quadros.
            ("key-int-max", "1024"),
        ];
        let (element, input, options): (_, _, &[_]) = match self {
            Self::Va => ("vah264enc", "NV12", VA),
            Self::VaLow => ("vah264lpenc", "NV12", VA),
            Self::Nv => (
                "nvh264enc",
                "NV12",
                &[
                    ("rc-mode", "cbr"),
                    ("tune", "ultra-low-latency"),
                    ("zerolatency", "true"),
                    ("bframes", "0"),
                    ("rc-lookahead", "0"),
                    ("gop-size", "-1"),
                    ("repeat-sequence-header", "true"),
                ],
            ),
            Self::X264 => (
                "x264enc",
                "NV12",
                &[
                    ("tune", "zerolatency"),
                    ("speed-preset", "superfast"),
                    ("sliced-threads", "true"),
                    ("threads", "4"),
                    ("bframes", "0"),
                    ("ref", "1"),
                    // O perfil High só sai com os dois, e eles poupam um décimo dos bits.
                    ("cabac", "true"),
                    ("dct8x8", "true"),
                    ("key-int-max", "2147483647"),
                    ("option-string", "scenecut=0"),
                ],
            ),
            Self::OpenH264 => (
                "openh264enc",
                "I420",
                &[
                    ("usage-type", "camera"),
                    ("complexity", "low"),
                    ("rate-control", "bitrate"),
                    ("enable-frame-skip", "false"),
                    ("scene-change-detection", "false"),
                    ("gop-size", "0"),
                    ("multi-thread", "4"),
                    ("slice-mode", "n-slices"),
                    ("num-slices", "4"),
                ],
            ),
            Self::Vp8 => (
                "vp8enc",
                "I420",
                &[
                    ("deadline", "1"),
                    ("cpu-used", "8"),
                    ("threads", "4"),
                    ("end-usage", "cbr"),
                    ("lag-in-frames", "0"),
                    ("keyframe-mode", "disabled"),
                    ("buffer-initial-size", "100"),
                    ("buffer-optimal-size", "100"),
                    ("buffer-size", "200"),
                ],
            ),
        };
        Recipe {
            element,
            input,
            options,
        }
    }

    /// Pede uma taxa, em bits por segundo a [`NOMINAL`] quadros. `rate` é a cadência de verdade.
    fn tune(self, element: &gst::Element, (bits, rate): (u32, u32)) {
        let thousands = (bits / 1_000).max(1).to_string();
        match self {
            Self::Va | Self::VaLow | Self::Nv => set(element, "bitrate", &thousands),
            Self::X264 => {
                set(element, "bitrate", &thousands);
                // O tempo também é contado na cadência nominal. O x264 precisa
                // de pelo menos dois quadros de margem para acertar a taxa sem
                // perder mudanças pequenas na tela quando a cadência cai.
                let two_frames = 2_000_u32.div_ceil(NOMINAL);
                let burst = (BURST * rate.clamp(1, NOMINAL) / NOMINAL).max(two_frames);
                set(element, "vbv-buf-capacity", &burst.to_string());
            }
            Self::OpenH264 => set(element, "bitrate", &bits.to_string()),
            Self::Vp8 => set(
                element,
                "target-bitrate",
                &bits.min(i32::MAX as u32).to_string(),
            ),
        }
    }
}

/// Uma imagem como a captura a entrega.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Shape {
    pub(super) caps: gst::Caps,
    /// Como girar a imagem para o monitor ficar de pé, no vocabulário do GStreamer.
    pub(super) turned: &'static str,
}

/// Um codificador aberto, para imagens de uma forma e quadros de um tamanho.
pub(super) struct Encoder {
    kind: Kind,
    convert: Line,
    encode: Line,
    /// A última imagem, já como o codificador a recebe.
    ready: Option<gst::Buffer>,
    /// A taxa em vigor, na cadência nominal, e a cadência de verdade.
    pace: (u32, u32),
    count: u64,
    tidy: Tidy,
    /// Depois de tudo o que está nela.
    _scene: Scene,
}

impl Encoder {
    /// Abre um codificador. `None` se ele não existe aqui ou não aceita esta imagem.
    pub(super) fn open(
        kind: Kind,
        shape: &Shape,
        (width, height): (u32, u32),
        quality: Quality,
    ) -> Option<Self> {
        let recipe = kind.recipe();
        let mut options = recipe.options.to_vec();
        // Antes do resto, para nem montar a conversão de um que não está instalado.
        options.push(("aud", "false"));
        let encoder = make(recipe.element, &options)?;
        let pace = (nominal(quality), quality.rate);
        kind.tune(&encoder, pace);
        let scene = Scene::new(|| {})?;
        scene.0.set_state(gst::State::Playing).ok()?;

        // O VP8 não tem onde dizer as cores, e quem o abre supõe as de definição comum.
        let colors = match kind {
            Kind::Vp8 => "bt601",
            _ => "bt709",
        };
        let memory = if kind.is_va() {
            "(memory:VAMemory)"
        } else {
            ""
        };
        let middle = format!(
            "video/x-raw{memory}, format={}, width={width}, height={height}, framerate={NOMINAL}/1, \
             pixel-aspect-ratio=1/1, interlace-mode=progressive, colorimetry={colors}",
            recipe.input
        );
        let direction = ("video-direction", shape.turned);
        let borders = ("add-borders", "false");
        let mut elements = match kind.is_va() {
            true => vec![make("vapostproc", &[borders, direction])?],
            false => {
                let options = [borders, ("n-threads", "4"), ("dither", "none")];
                vec![make("videoconvertscale", &options)?]
            }
        };
        if !kind.is_va() && shape.turned != "identity" {
            // Depois da conversão, que já deixou a imagem menor.
            elements.push(make("videoflip", &[direction])?);
        }
        elements.push(make("capsfilter", &[("caps", &middle)])?);
        // A conversão mantém a cadência da imagem, que na captura não quer dizer nada.
        let mut source = shape.caps.clone();
        for structure in source.make_mut().iter_mut() {
            structure.remove_field("max-framerate");
            structure.set("framerate", gst::Fraction::new(NOMINAL as i32, 1));
        }
        let convert = Line::new(&scene.0, elements, &source)?;

        let output = match kind {
            Kind::Vp8 => "video/x-vp8",
            _ => "video/x-h264, profile=high, stream-format=byte-stream, alignment=au",
        };
        // O nível só muda com o tamanho, e o maior que combinamos serve para todos. O x264 confere os limites.
        let level = match kind {
            Kind::X264 => ", level=(string)4.2",
            _ => "",
        };
        let output = make("capsfilter", &[("caps", &format!("{output}{level}"))])?;
        let encode = Line::new(&scene.0, vec![encoder, output], &convert.caps()?)?;
        Some(Self {
            kind,
            convert,
            encode,
            ready: None,
            pace,
            count: 0,
            tidy: Tidy::painted(),
            _scene: scene,
        })
    }

    /// Converte uma imagem nova, da forma dita em [`Self::open`]. Falso se não deu.
    pub(super) fn load(&mut self, image: gst::Buffer) -> bool {
        self.ready = self
            .convert
            .push(image)
            .then(|| self.convert.pull(PATIENCE))
            .flatten();
        self.ready.is_some()
    }

    /// Comprime a última imagem. `None` se não deu: um codificador que devolve menos quadros do que recebe não
    /// serve.
    pub(super) fn encode(&mut self, key: bool, quality: Quality) -> Option<Frame> {
        let mut image = self.ready.clone()?;
        // Um relógio regular, porque alguns codificadores tiram dele a cadência, e dela a conta de bits.
        let time =
            |count| gst::ClockTime::from_nseconds(count * 1_000_000_000 / u64::from(NOMINAL));
        let stamp = image.make_mut();
        stamp.set_pts(time(self.count));
        stamp.set_dts(gst::ClockTime::NONE);
        stamp.set_duration(time(1));
        self.count += 1;

        self.tune(key, quality);
        if key {
            let event = UpstreamForceKeyUnitEvent::builder().all_headers(true);
            self.encode.ask(event.build());
        }
        if !self.encode.push(image) {
            return None;
        }
        let coded = self.encode.pull(PATIENCE)?;
        let bytes = coded.map_readable().ok()?;
        match self.kind {
            Kind::Vp8 => Some(Frame {
                // O primeiro bit diz se o quadro depende de outro.
                key: bytes.first()? & 1 == 0,
                bytes: bytes.to_vec(),
            }),
            _ => self.tidy.frame(&bytes),
        }
    }

    fn tune(&mut self, key: bool, quality: Quality) {
        let pace = (nominal(quality), quality.rate);
        let (now, wanted) = (self.pace.0, pace.0);
        let worth = match self.kind.is_va() {
            // Aqui, mudar a taxa faz do próximo quadro um inteiro.
            true => now != wanted && (key || is_worth(now, wanted)),
            // Nos outros vale já, sem recomeçar nada.
            false => self.pace != pace,
        };
        if let Some(element) = self.encode.head().filter(|_| worth) {
            self.kind.tune(element, pace);
            self.pace = pace;
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
