//! Abre os vídeos de `fixtures/video`. Cada um saiu do codificador de verdade de um sistema.
#![cfg(target_os = "macos")]

mod comum;

use std::path::Path;
use std::time::Instant;

use kkvm_lab::scene::Clip;
use kkvm_media::{Coded, Format, Watched};

use comum::{Viewer, number};

fn folder() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/video"))
}

/// Os quadros de um arquivo, com o número da cena em cada um.
fn frames(path: &Path) -> impl Iterator<Item = (u32, Coded)> + use<> {
    let bytes = std::fs::read(path).expect("arquivo");
    let clip = Clip::from_bytes(&bytes).expect("arquivo inteiro");
    let coded = |(key, bytes): (bool, Vec<u8>)| Coded {
        key,
        at: Instant::now(),
        bytes: bytes.into(),
    };
    (1..).zip(clip.0.into_iter().map(coded))
}

#[test]
fn cada_quadro_da_a_sua_imagem_antes_de_o_seguinte_entrar() {
    let studio = kkvm_media_macos::studio();
    assert_eq!(studio.decodes(), [Format::H264]);
    let files = std::fs::read_dir(folder()).expect("amostras");
    let mut paths: Vec<_> = files.map(|file| file.expect("arquivo").path()).collect();
    paths.retain(|path| path.extension().is_some_and(|kind| kind == "h264"));
    assert!(paths.iter().any(|path| path.ends_with("macos.h264")));
    for path in paths {
        let viewer = Viewer::new(&*studio);
        for (expected, frame) in frames(&path) {
            viewer.push(frame, true);
            // O seguinte ainda não entrou: esta imagem só pode ser a deste quadro.
            let (count, picture) = viewer.see();
            assert_eq!(count, u64::from(expected), "{}", path.display());
            assert_eq!(number(&picture), Ok(expected), "{}", path.display());
        }
    }
}

#[test]
fn depois_de_um_quadro_estragado_o_proximo_inteiro_recomeca() {
    let path = folder().join("macos.h264");
    let keys = frames(&path).filter(|(_, frame)| frame.key);
    assert_eq!(keys.map(|(number, _)| number).collect::<Vec<_>>(), [1, 7]);

    let viewer = Viewer::new(&*kkvm_media_macos::studio());
    for (expected, mut frame) in frames(&path) {
        if expected == 2 {
            let mut bytes = frame.bytes.to_vec();
            // O marcador e o tipo ficam. Os dados viram lixo.
            bytes[5..].fill(0xA5);
            frame.bytes = bytes.into();
        }
        viewer.push(frame, true);
        match expected {
            2 => assert_eq!(viewer.news(), Watched::NeedKey),
            // Dependem do que se estragou.
            3..=6 => {}
            _ => assert_eq!(number(&viewer.see().1), Ok(expected)),
        }
    }
}
