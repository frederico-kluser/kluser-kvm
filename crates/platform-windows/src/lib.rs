//! Adaptador de Windows 11: captura, aplicação de entrada, observação local e diagnóstico.
//!
//! O processo que usa este crate deve ser mínimo e **não pode ter interface**. Se ele registrasse o
//! teclado no Raw Input, como fazem as bibliotecas de janelas, o Windows deixaria de chamar os
//! ganchos dele enquanto uma janela sua estivesse em foco.
//!
//! O que acontece quando ele morre:
//!
//! - os ganchos somem junto, e o teclado e o mouse voltam a ser deste computador no evento seguinte;
//! - o que ele aplicou com `SendInput` **continua pressionado**. Outro processo precisa soltar.
//!
//! Uma janela com mais privilégio em primeiro plano, como o Gerenciador de Tarefas, esconde a entrada
//! dos ganchos e descarta a que é aplicada. Sob o ponteiro ela faz o mesmo com os cliques. Nos dois
//! casos a captura termina com [`DeviceError::Partial`] e a aplicação, com
//! [`InjectError::Rejected`]. O programa nunca pede para rodar como administrador.
//! Enquanto ela está na frente nem a soltura do que ficou pressionado funciona: ela também devolve
//! [`InjectError::Rejected`] e precisa ser tentada de novo depois.
//!
//! As contas, a tradução de teclas e a contabilidade são puras e testadas em todos os sistemas.
//!
//! [`DeviceError::Partial`]: kkvm_platform::DeviceError::Partial
//! [`InjectError::Rejected`]: kkvm_platform::InjectError::Rejected

#![cfg_attr(not(windows), allow(dead_code))]

mod held;
mod keys;
mod pointer;
mod watch;
#[cfg(windows)]
mod win;

#[cfg(all(windows, feature = "bench"))]
pub use win::bench;
#[cfg(windows)]
pub use win::{end_process, run};
