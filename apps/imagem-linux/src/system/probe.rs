//! Diagnóstico sem abrir o portal, a tela ou uma conexão com o PipeWire.

use std::os::unix::net::UnixStream;

use kkvm_media::Format;
use kkvm_media_linux::protocol::{Able, Event, Piece, send};

use super::{decoder, encoder};

pub(super) fn run(mut link: UnixStream) {
    let able = discover();
    let _ = send(&mut link, &Event::Able(able));
}

fn discover() -> Able {
    let mut able = Able::default();
    let exists = |name: &str| gst::ElementFactory::find(name).is_some();
    if gst::init().is_err()
        || !["capsfilter", "videoconvertscale", "videoflip"]
            .into_iter()
            .all(exists)
    {
        able.lacks.push(Piece::Gstreamer);
        return able;
    }
    let captures = exists("pipewiresrc")
        && gst::DeviceProviderFactory::find("pipewiredeviceprovider").is_some();
    if !captures {
        able.lacks.push(Piece::Source);
    }
    for format in [Format::H264, Format::Vp8] {
        let can_encode = encoder::Kind::all(format)
            .iter()
            .any(|kind| exists(kind.name()) && (!kind.is_va() || exists("vapostproc")));
        if can_encode && captures {
            able.encodes.push(format);
        } else if !can_encode && format == Format::H264 {
            able.lacks.push(Piece::Encoder);
        }
        if decoder::Kind::all(format)
            .iter()
            .any(|kind| exists(kind.name()))
        {
            able.decodes.push(format);
        } else if format == Format::H264 {
            able.lacks.push(Piece::Decoder);
        }
    }
    able
}
