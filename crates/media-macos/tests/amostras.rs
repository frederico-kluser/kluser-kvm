//! Abre os vídeos de `fixtures/video`. Cada um saiu do codificador de verdade de um sistema.
#![cfg(target_os = "macos")]

mod comum;

use std::time::Instant;

use kkvm_lab::scene::{Clip, samples};
use kkvm_media::{Coded, Format, Watched};

use comum::{Viewer, number};

/// Os quadros de um arquivo, com o número da cena em cada um.
fn frames(clip: Clip) -> impl Iterator<Item = (u32, Coded)> {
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
    for (path, clip) in samples() {
        let viewer = Viewer::new(&*studio);
        for (expected, frame) in frames(clip) {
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
    let (_, clip) = samples()
        .find(|(path, _)| path.ends_with("macos.h264"))
        .expect("amostra do macOS");
    let keys = frames(clip.clone()).filter(|(_, frame)| frame.key);
    assert_eq!(keys.map(|(number, _)| number).collect::<Vec<_>>(), [1, 7]);

    let viewer = Viewer::new(&*kkvm_media_macos::studio());
    for (expected, mut frame) in frames(clip) {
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
