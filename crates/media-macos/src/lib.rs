//! A imagem da tela no macOS: seletor do sistema, captura, compressão e decodificação.
//!
//! Só `system` chama o macOS. O seletor e a autorização permanente do monitor
//! principal são caminhos separados. Consultar formatos nunca abre a tela.

// Fora do macOS a parte pura existe só para os ensaios.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

#[cfg(any(not(target_os = "macos"), test))]
mod absent;
#[cfg(test)]
#[path = "../tests/comum/mod.rs"]
mod comum;
mod flow;
mod nal;
mod place;
mod slot;
mod sps;
#[cfg(target_os = "macos")]
mod system;

use std::sync::Arc;

use kkvm_media::Studio;

#[cfg(target_os = "macos")]
pub use system::{request_screen_permission, screen_permission};

/// Captura, codificador e decodificador deste computador. Fora do macOS, nada disso existe.
///
/// Quem mostra a tela precisa rodar o laço da `NSApplication` na thread principal, como a interface faz: é
/// nele que o seletor aparece. O resto vem de threads quaisquer.
pub fn studio() -> Arc<dyn Studio> {
    #[cfg(target_os = "macos")]
    return Arc::new(system::Mac);
    #[cfg(not(target_os = "macos"))]
    Arc::new(absent::Absent)
}
