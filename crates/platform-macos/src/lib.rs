//! Adaptador de macOS: captura, aplicação de entrada, observação local e diagnóstico.
//!
//! As decisões ficam em módulos puros, compilados e testados em todos os sistemas. Só `system` chama
//! o macOS.

// Fora do macOS a parte pura existe só para os testes.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

mod diagnosis;
#[cfg(target_os = "macos")]
mod system;

/// Diagnóstico das permissões deste processo. Consultar nunca abre diálogo.
#[cfg(target_os = "macos")]
pub fn diagnosis() -> Box<dyn kkvm_platform::Diagnosis> {
    Box::new(diagnosis::Diagnoser::new(
        system::probe::System,
        std::sync::Arc::default(),
    ))
}
