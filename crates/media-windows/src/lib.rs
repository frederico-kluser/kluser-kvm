//! Imagem da tela no Windows: captura, compressão e decodificação.
//!
//! Tudo é do próprio sistema: o seletor e a captura são do `Windows.Graphics.Capture`, e o H.264 é da Media
//! Foundation, na placa de vídeo quando ela prova que funciona e no processador quando não.
//!
//! Este crate roda no processo da **interface**, porque o seletor só abre se uma janela do programa está na
//! frente. Se outro programa está, ele espera a pessoa voltar a este.
//!
//! O que o Windows não garante, e quem usa precisa saber:
//!
//! - o seletor não diz qual monitor foi escolhido. O lugar dele só é informado quando o nome e o tamanho são de um
//!   monitor só; dois monitores iguais ficam sem lugar;
//! - a borda amarela em volta do que é mostrado é do sistema, e fica à vista enquanto a captura existe;
//! - as edições N do Windows só têm imagem com o Media Feature Pack. Sem ele as listas de formatos vêm vazias.
//!
//! O que não depende do Windows (o formato dos quadros, os cabeçalhos, a escolha do monitor e as provas dos
//! codificadores) é puro e testado em todos os sistemas.

#![cfg_attr(not(windows), allow(dead_code))]

#[cfg(not(windows))]
mod absent;
mod annexb;
mod bits;
mod place;
mod proof;
mod size;
mod sps;
#[cfg(windows)]
mod win;

use std::sync::Arc;

#[cfg(not(windows))]
use absent::System;
use kkvm_media::Studio;
#[cfg(windows)]
use win::System;

/// A captura, o codificador e o decodificador deste computador.
pub fn studio() -> Arc<dyn Studio> {
    Arc::new(System)
}
