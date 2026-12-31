//! Adaptador de macOS: captura, aplicação de entrada, observação local e diagnóstico.
//!
//! As decisões ficam em módulos puros, compilados e testados em todos os sistemas. Só `system` chama
//! o macOS. Nada aqui abre diálogo, exceto [`kkvm_platform::Diagnosis::request`].
//!
//! Se o processo morrer, inclusive por `SIGKILL`, o sistema devolve teclado, mouse e cursor
//! sozinho. Teclas aplicadas por ele continuam pressionadas para os aplicativos, e outro processo
//! precisa soltá-las: chame [`kkvm_platform::Injector::key`] com [`kkvm_platform::Phase::Up`], que
//! sempre entrega a soltura, mesmo sem ter visto a descida.

// Fora do macOS a parte pura existe só para os testes.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

#[cfg(any(not(target_os = "macos"), test))]
mod absent;
mod capture;
mod clicks;
mod cover;
mod diagnosis;
mod exit_key;
mod inject;
mod keys;
mod pointer;
#[cfg(target_os = "macos")]
mod system;
mod watch;
mod wheel;

#[cfg(target_os = "macos")]
pub use system::{InputActivity, be_interactive, input_activity};

use kkvm_platform::Platform;

/// Roda `body` com a plataforma aberta e devolve o que ele devolver.
///
/// No macOS a thread principal fica com o laço de eventos do sistema, que entrega o atalho global da
/// tecla de saída e os avisos de suspensão, e `body` roda em outra. Chame de `main`, uma vez. O
/// processo não aparece no Dock e nunca fica em primeiro plano. Nos demais sistemas `body` roda aqui
/// mesmo e tudo responde que não existe.
pub fn run(body: impl FnOnce(Box<dyn Platform>) -> i32 + Send + 'static) -> i32 {
    #[cfg(target_os = "macos")]
    return system::main_loop::run(body);
    #[cfg(not(target_os = "macos"))]
    body(Box::new(absent::Absent))
}
