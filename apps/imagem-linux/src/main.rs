//! Processo que mostra e decodifica a imagem da tela no Linux.
//!
//! O Kluser KVM abre um por imagem e conversa com ele pela entrada padrão. Ele pergunta ao portal o que mostrar,
//! recebe a tela pelo PipeWire e comprime com o GStreamer, ou decodifica o que vem do outro computador. Não
//! abre janela, rede nem arquivo, e termina quando a conversa acaba.

// As decisões são compiladas e testadas em todo sistema. O resto só existe no Linux.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

mod bits;
mod flow;
mod nal;
mod pace;
mod place;
mod sps;
#[cfg(target_os = "linux")]
mod system;

use std::io::IsTerminal;
use std::process::ExitCode;

fn main() -> ExitCode {
    // Aberto à mão, não há quem lhe diga o que fazer.
    if std::io::stdin().is_terminal() {
        eprintln!(
            "Este programa é uma parte do Kluser KVM e não funciona sozinho. Abra o kluser-kvm."
        );
        return ExitCode::from(2);
    }
    #[cfg(target_os = "linux")]
    system::run();
    ExitCode::from(1)
}
