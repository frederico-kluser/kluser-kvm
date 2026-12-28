//! Decodificação.

use std::time::Duration;

use gst::prelude::*;
use gst_video::prelude::*;
use kkvm_media::{Colors, Format, Layout, Matrix};
use kkvm_media_linux::protocol::Image;
use kkvm_media_linux::slots::plan;

use super::line::Line;
use super::{Scene, coded, make};
use crate::nal::{Frame, Tidy};
use crate::sps::Info;

/// Um decodificador que demora tanto travou, ou espera pelo próximo quadro para soltar este.
const PATIENCE: Duration = Duration::from_secs(1);

/// Decodificadores, do preferido ao último.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// VA-API, da Intel e da AMD.
    Va,
    /// Do FFmpeg.
    Av,
    OpenH264,
    /// Do FFmpeg.
    AvVp8,
    Vpx,
}

impl Kind {
    /// Os que servem para um formato.
    pub(super) const fn all(format: Format) -> &'static [Self] {
        match format {
            Format::H264 => &[Self::Va, Self::Av, Self::OpenH264],
            Format::Vp8 => &[Self::AvVp8, Self::Vpx],
        }
    }

    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::Va => "vah264dec",
            Self::Av => "avdec_h264",
            Self::OpenH264 => "openh264dec",
            Self::AvVp8 => "avdec_vp8",
            Self::Vpx => "vp8dec",
        }
    }

    const fn format(self) -> Format {
        match self {
            Self::Va | Self::Av | Self::OpenH264 => Format::H264,
            Self::AvVp8 | Self::Vpx => Format::Vp8,
        }
    }

    /// Threads que dividem um quadro. Dividir entre quadros atrasaria cada um deles.
    const fn options(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Av | Self::AvVp8 => &[
                ("thread-type", "slice"),
                ("max-threads", "4"),
                ("std-compliance", "normal"),
                ("output-corrupt", "false"),
            ],
            Self::Vpx => &[("threads", "4")],
            Self::Va | Self::OpenH264 => &[],
        }
    }
}

/// Um decodificador aberto.
pub(super) struct Decoder {
    line: Line,
    /// Com o que ele foi aberto.
    info: Option<Info>,
    _scene: Scene,
}

impl Decoder {
    /// Abre um decodificador. `None` se ele não existe aqui.
    pub(super) fn open(kind: Kind, info: Option<Info>) -> Option<Self> {
        let decoder = make(kind.name(), kind.options())?;
        let scene = Scene::new(|| {})?;
        scene.0.set_state(gst::State::Playing).ok()?;
        let plain = [("caps", "video/x-raw, format={ NV12, I420 }")];
        let elements = vec![decoder, make("capsfilter", &plain)?];
        let mut caps = coded(kind.format());
        if let Some(info) = info {
            let caps = caps.make_mut();
            // Um dos decodificadores só aceita quem diz o perfil.
            caps.set("profile", if info.profile == 100 { "high" } else { "main" });
            caps.set("width", info.width as i32);
            caps.set("height", info.height as i32);
        }
        Some(Self {
            line: Line::new(&scene.0, elements, &caps)?,
            info,
            _scene: scene,
        })
    }

    /// Decodifica um quadro e deixa a imagem em `slot`. `None` se ele não gerou uma.
    pub(super) fn decode(&mut self, frame: &Frame, slot: &mut [u8]) -> Option<Image> {
        // O que restasse de um quadro atrasado apareceria no lugar deste.
        while self.line.pull(Duration::ZERO).is_some() {}
        if !self.line.push(gst::Buffer::from_slice(frame.bytes.clone())) {
            return None;
        }
        let picture = self.line.pull(PATIENCE)?;
        let shape = gst_video::VideoInfo::from_caps(&*self.line.caps()?).ok()?;
        let picture = gst_video::VideoFrame::from_buffer_readable(picture, &shape).ok()?;
        copy(&picture, self.info, slot)
    }
}

/// Põe a imagem no lugar pedido. É a única cópia entre o decodificador e a janela.
fn copy(
    picture: &gst_video::VideoFrame<gst_video::video_frame::Readable>,
    info: Option<Info>,
    slot: &mut [u8],
) -> Option<Image> {
    let layout = match picture.format() {
        gst_video::VideoFormat::Nv12 => Layout::Nv12,
        gst_video::VideoFormat::I420 => Layout::I420,
        _ => return None,
    };
    let (width, height) = (picture.width(), picture.height());
    let planes = plan(layout, width, height)?;
    for (plane, (start, row)) in planes.into_iter().enumerate() {
        let from = picture.plane_data(plane as u32).ok()?;
        let stride = usize::try_from(*picture.plane_stride().get(plane)?).ok()?;
        let (_, rows) = layout.size(plane, width, height);
        let to = slot.get_mut(start..start + row * rows)?;
        if stride < row {
            return None;
        }
        for (index, to) in to.chunks_exact_mut(row).enumerate() {
            let at = index.checked_mul(stride)?;
            to.copy_from_slice(from.get(at..)?.get(..row)?);
        }
    }
    // Quem comprimiu diz as cores no cabeçalho. No VP8, elas são sempre estas.
    let common = Colors {
        matrix: Matrix::Bt601,
        full: false,
    };
    Some(Image {
        width,
        height,
        layout,
        colors: info.map_or(common, |info| info.colors),
    })
}

/// Decodifica uma sequência de um formato, com o primeiro decodificador que funcionar.
pub(super) struct Opener {
    format: Format,
    kinds: &'static [Kind],
    decoder: Option<Decoder>,
    tidy: Tidy,
}

impl Opener {
    pub(super) fn new(format: Format) -> Self {
        Self::with(format, Kind::all(format))
    }

    /// Só com estes decodificadores.
    pub(super) fn with(format: Format, kinds: &'static [Kind]) -> Self {
        Self {
            format,
            kinds,
            decoder: None,
            tidy: Tidy::default(),
        }
    }

    /// O decodificador em uso.
    #[cfg(test)]
    pub(super) fn kind(&self) -> Option<Kind> {
        self.decoder.as_ref().and(self.kinds.first()).copied()
    }

    /// Decodifica um quadro. `None` se ele não gerou imagem: só um que se decodifica sozinho recomeça.
    pub(super) fn decode(&mut self, bytes: &[u8], slot: &mut [u8]) -> Option<Image> {
        let frame = match self.format {
            Format::H264 => self.tidy.frame(bytes)?,
            Format::Vp8 => {
                let key = bytes.first()? & 1 == 0;
                if key {
                    let head = bytes.get(..10)?;
                    if head[3..6] != [0x9d, 0x01, 0x2a] {
                        return None;
                    }
                    let side =
                        |i: usize| u32::from(u16::from_le_bytes([head[i], head[i + 1]]) & 0x3fff);
                    plan(Layout::I420, side(6), side(8))?;
                }
                Frame {
                    key,
                    bytes: bytes.to_vec(),
                }
            }
        };
        let info = self.tidy.info;
        if self
            .decoder
            .as_ref()
            .is_some_and(|decoder| decoder.info != info)
        {
            // Outro tamanho ou outras cores.
            self.decoder = None;
        }
        if let Some(decoder) = &mut self.decoder
            && let Some(image) = decoder.decode(&frame, slot)
        {
            return Some(image);
        }
        if !frame.key {
            return None;
        }
        // Um quadro que se decodifica sozinho serve para experimentar os outros.
        while let Some(kind) = self.kinds.first() {
            let mut decoder = Decoder::open(*kind, info);
            let image = decoder
                .as_mut()
                .and_then(|decoder| decoder.decode(&frame, slot));
            if image.is_some() {
                self.decoder = decoder;
                return image;
            }
            self.kinds = &self.kinds[1..];
        }
        None
    }

    /// Se não resta decodificador para tentar.
    pub(super) fn is_exhausted(&self) -> bool {
        self.kinds.is_empty()
    }
}

#[cfg(test)]
mod tests;
