use std::sync::Arc;

use super::super::encoder::{Encoder, Kind as Compressor, Shape, tests::clip};
use super::*;
use kkvm_lab::scene;
use kkvm_media::{Picture, Quality};
use kkvm_media_linux::slots::SIZE;

fn read(image: Image, slot: &[u8]) -> Result<u32, String> {
    let Image {
        width,
        height,
        colors,
        layout,
    } = image;

    let parts = plan(layout, width, height).unwrap();
    let planes: Vec<_> = parts
        .iter()
        .enumerate()
        .map(|(plane, &(start, row))| {
            let (_, rows) = layout.size(plane, width, height);
            (slot[start..start + row * rows].to_vec(), row)
        })
        .collect();
    let picture = Picture {
        width,
        height,
        colors,
        layout,
        planes: Arc::new(planes),
    };
    scene::read((width, height), |x, y| picture.rgb(x, y))
}

#[test]
fn um_quadro_entra_e_a_cena_dele_sai() {
    for format in [Format::H264, Format::Vp8] {
        let frames = clip(format);
        let mut opener = Opener::new(format);
        let mut slot = vec![0; SIZE];
        for (n, (_, bytes)) in (1..).zip(frames.0) {
            let image = opener.decode(&bytes, &mut slot).expect("imagem");
            assert!(opener.kind().is_some());
            assert_eq!((image.width, image.height), (640, 360));
            assert_eq!(read(image, &slot), Ok(n), "{format:?}");
        }
    }
}

#[test]
fn um_quadro_dependente_nao_abre_a_sequencia() {
    for format in [Format::H264, Format::Vp8] {
        let frames = clip(format);
        let mut opener = Opener::new(format);
        let mut slot = vec![0; SIZE];
        assert!(opener.decode(&[], &mut slot).is_none());
        assert!(opener.decode(&frames.0[1].1, &mut slot).is_none());
        assert!(opener.decode(&frames.0[6].1, &mut slot).is_some());
    }
}

/// O mesmo monitor sintético e o mesmo x264 em todas as máquinas, mesmo com GPU.
/// Devolve os bits produzidos e o orçamento somado de todos os quadros.
fn moving(frames: impl IntoIterator<Item = (Quality, u32, u32)>) -> (u64, u64) {
    gst::init().unwrap();
    let caps = gst::Caps::builder("video/x-raw")
        .field("format", "BGRx")
        .field("width", scene::FULL_HD.0 as i32)
        .field("height", scene::FULL_HD.1 as i32)
        .build();
    let shape = Shape {
        caps,
        turned: "identity",
    };
    let mut current = None;
    let mut opener = Opener::new(Format::H264);
    let mut slot = vec![0; SIZE];
    let mut bits = 0;
    let mut budget = 0;
    for (index, (quality, mark, motion)) in frames.into_iter().enumerate() {
        let size = kkvm_media::fit(scene::FULL_HD.0, scene::FULL_HD.1, quality.pixels);
        let key = current.as_ref().is_none_or(|(old, _)| *old != size);
        if key {
            let encoder = Encoder::open(Compressor::X264, &shape, size, quality).expect("x264");
            current = Some((size, encoder));
        }
        let (_, encoder) = current.as_mut().unwrap();
        let mut bytes = vec![0; (scene::FULL_HD.0 * scene::FULL_HD.1 * 4) as usize];
        scene::paint_full(&mut bytes, mark, Some(motion));
        assert!(encoder.load(gst::Buffer::from_mut_slice(bytes)));
        let frame = encoder.encode(key, quality).expect("quadro");
        let image = opener.decode(&frame.bytes, &mut slot).expect("imagem");
        assert_eq!((image.width, image.height), size);
        assert_eq!(read(image, &slot), Ok(mark), "quadro {index}");
        bits += frame.bytes.len() as u64 * 8;
        budget += u64::from(quality.bitrate / quality.rate);
    }
    (bits, budget)
}

#[test]
fn queda_da_banda_em_900p_preserva_as_marcas_em_movimento() {
    let frames = (0..32).map(|index| {
        let request = Quality {
            pixels: 1_600 * 900,
            rate: 30,
            bitrate: if index < 8 { 1_700_000 } else { 250_000 },
        };
        let quality = crate::pace::readable(request, scene::FULL_HD);
        (quality, 37_000_000 + index * 33_333, index * 2)
    });
    moving(frames);
}

#[test]
#[ignore = "36.000 quadros sintéticos com o x264, em modo otimizado"]
fn variacoes_de_banda_preservam_as_marcas_e_respeitam_o_total_de_bits() {
    const LARGE: u32 = 1_920 * 1_080;
    const MEDIUM: u32 = 1_600 * 900;
    const SMALL: u32 = 1_280 * 720;
    // Vinte ciclos com e sem troca de resolução. Depois, ficar no mínimo
    // tempo bastante para observar os quadros dependentes e o total da taxa.
    for (count, fixed) in [
        (12_000, None),
        (12_000, Some(LARGE)),
        (6_000, Some(SMALL)),
        (6_000, Some(MEDIUM)),
    ] {
        let mut random = 1_u32;
        let mut elapsed = 7_u32;
        let frames = (0..count).map(|index| {
            random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let phase = (index / 12) % 50;
            let (pixels, rate, bitrate) = match (fixed, phase) {
                (None, 0..=10) => (LARGE, 60, 5_800_000 + random % 6_200_000),
                (None, 11..=16) => (LARGE, 60, 250_000 + random % 800_000),
                (None, 17..=34) => (MEDIUM, 30, 1_300_000 + random % 2_200_000),
                (None, 35..=37) => (MEDIUM, 30, 250_000 + random % 300_000),
                (None, _) => (SMALL, 30, 250_000 + random % 700_000),
                (Some(LARGE), 0..=11) => (LARGE, 60, 7_000_000 + random % 5_000_000),
                (Some(LARGE), 12..=18) => (LARGE, 60, 250_000 + random % 1_000_000),
                (Some(LARGE), 19..=41) => (LARGE, 30, 2_000_000 + random % 4_000_000),
                (Some(LARGE), _) => (LARGE, 30, 250_000 + random % 900_000),
                (Some(pixels), _) => (pixels, 30, 250_000),
            };
            let request = Quality {
                pixels,
                rate,
                bitrate,
            };
            let quality = crate::pace::readable(request, scene::FULL_HD);
            elapsed += 1_000_000 / quality.rate;
            (quality, elapsed + random % 4_000, elapsed / 16_667)
        });
        let (bits, budget) = moving(frames);
        println!("{count} quadros, {bits} bits de {budget}");
        assert!(bits <= budget);
    }
}
