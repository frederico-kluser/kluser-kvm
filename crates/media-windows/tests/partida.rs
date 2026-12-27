//! A biblioteca de vídeo só entra na memória quando alguém usa a imagem. As edições N do Windows não a têm, e um
//! programa ligado a ela do jeito comum nem abriria ali.
//!
//! Este ensaio fica sozinho no arquivo: qualquer outro no mesmo processo a carregaria.

#![cfg(windows)]

use std::time::Instant;

use kkvm_media::Format;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::core::{PCWSTR, w};

#[test]
fn nada_de_video_e_carregado_antes_da_hora() {
    // SAFETY: só pergunta, com um nome estático.
    let is_loaded = |name: PCWSTR| unsafe { GetModuleHandleW(name) }.is_ok();
    let late = [w!("mfplat.dll"), w!("d3dcompiler_47.dll")];
    assert_eq!(late.map(is_loaded), [false; 2], "ao começar");
    let studio = kkvm_media_windows::studio();
    assert_eq!(late.map(is_loaded), [false; 2], "só por existir");
    let asking = Instant::now();
    assert_eq!(studio.decodes(), [Format::H264]);
    let opens = asking.elapsed();
    assert_eq!(late.map(is_loaded), [true, false]);
    let asking = Instant::now();
    // O Cargo executa este teste em deps, separado do executável de captura.
    // Uma instalação sem o auxiliar ainda recebe, mas não oferece a própria tela.
    let helper = std::env::current_exe()
        .unwrap()
        .with_file_name("kluser-kvm-captura.exe");
    assert!(!helper.is_file());
    assert!(studio.encodes().is_empty());
    let shows = asking.elapsed();
    println!(
        "medida: a primeira pergunta sobre abrir leva {opens:?}, e a sobre mostrar sem o auxiliar, {shows:?}"
    );
}
