//! Usa somente a cena sintética. O ensaio nunca abre a tela ou o portal.
use super::super::{press::Press, source};
use super::*;
use kkvm_lab::scene::{self, Clip};

fn scene(number: u32) -> source::Image {
    let size = (640_u32, 360_u32);
    let caps = gst::Caps::builder("video/x-raw")
        .field("format", "BGRA")
        .field("width", size.0 as i32)
        .field("height", size.1 as i32)
        .build();
    source::Image {
        shape: source::Shape::new(&caps, gst_video::VideoOrientationMethod::Identity),
        buffer: gst::Buffer::from_mut_slice(scene::bgra(size, number)),
    }
}

pub(in crate::system) fn clip(format: Format) -> Clip {
    gst::init().unwrap();
    let mut press = Press::new(format);
    let frames = (1..=12).map(|number| {
        let key = matches!(number, 1 | 7);
        let frame = press
            .encode(scene(number), true, key, Quality::FULL)
            .expect("quadro");
        assert!(!key || frame.key);
        (frame.key, frame.bytes)
    });
    Clip(frames.collect())
}

#[test]
fn redimensionar_reabre_com_cabecalho_e_a_tela_parada_pode_repetir() {
    gst::init().unwrap();
    let mut press = Press::new(Format::H264);
    let mut quality = Quality::FULL;
    for (new, pixels) in [(true, 640 * 360), (false, 640 * 360), (false, 320 * 180)] {
        quality.pixels = pixels;
        let frame = press
            .encode(scene(1), new, true, quality)
            .expect("codificar");
        assert!(frame.key);
        let mut tidy = Tidy::default();
        tidy.frame(&frame.bytes).expect("cabeçalhos");
        let info = tidy.info.unwrap();
        assert_eq!(info.width * info.height, pixels);
    }
}

#[test]
#[ignore = "grava a cena sintética no arquivo pedido"]
fn gravar_amostra() {
    let file = std::env::var_os("KKVM_AMOSTRA").unwrap();
    std::fs::write(file, clip(Format::H264).to_bytes()).unwrap();
}
