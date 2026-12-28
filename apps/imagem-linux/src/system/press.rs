//! Mantém o codificador enquanto o formato da captura e o tamanho de saída servem.

use gst_video::VideoOrientationMethod as Turned;
use kkvm_media::{Format, Quality, fit};

use super::encoder::{Encoder, Kind, Shape};
use super::source::Image;
use crate::nal::Frame;

pub(super) struct Press {
    format: Format,
    current: Option<Active>,
}

struct Active {
    shape: Shape,
    size: (u32, u32),
    encoder: Encoder,
    kind: Kind,
}

impl Press {
    pub(super) fn new(format: Format) -> Self {
        Self {
            format,
            current: None,
        }
    }

    /// Uma falha na placa só custa um quadro-chave. A imagem nova é entregue ao próximo codificador.
    pub(super) fn encode(
        &mut self,
        image: Image,
        fresh: bool,
        key: bool,
        quality: Quality,
    ) -> Option<Frame> {
        let (w, h) = image.shape.size()?;
        let size = fit(w, h, quality.pixels);
        let shape = Shape {
            caps: image.shape.caps.clone(),
            turned: match image.shape.turned {
                Turned::Identity => "identity",
                Turned::_90r => "90r",
                Turned::_90l => "90l",
                Turned::_180 => "180",
                Turned::Horiz => "horiz",
                Turned::Vert => "vert",
                Turned::UlLr => "ul-lr",
                Turned::UrLl => "ur-ll",
                _ => return None,
            },
        };
        let mut kinds = Kind::all(self.format).iter().copied();
        if let Some(active) = &mut self.current
            && active.size == size
            && active.shape == shape
        {
            if (!fresh || active.encoder.load(image.buffer.clone()))
                && let Some(frame) = active.encoder.encode(key, quality)
                && (!key || frame.key)
            {
                return Some(frame);
            }
            // Não experimentar outra vez o que já falhou com esta forma.
            kinds.find(|kind| *kind == active.kind)?;
        }
        self.current = None;
        for kind in kinds {
            if image.shape.is_on_card() && !kind.is_va() {
                continue;
            }
            let Some(mut encoder) = Encoder::open(kind, &shape, size, quality) else {
                continue;
            };
            if encoder.load(image.buffer.clone())
                && let Some(frame) = encoder.encode(true, quality)
                && frame.key
            {
                self.current = Some(Active {
                    shape,
                    size,
                    encoder,
                    kind,
                });
                return Some(frame);
            }
        }
        None
    }
}
