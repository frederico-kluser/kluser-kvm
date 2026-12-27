//! Processo que captura e aplica a entrada.
//!
//! O Kluser KVM inicia um por sessão e conversa com ele pela entrada e pela saída padrão. Ele não abre janela,
//! rede nem arquivo. Se cair, o sistema devolve o teclado e o mouse sozinho.

// No Windows, nem um console aparece.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::io::IsTerminal;
use std::process::ExitCode;

#[cfg(target_os = "linux")]
use kkvm_platform_linux as system;
#[cfg(target_os = "macos")]
use kkvm_platform_macos as system;
#[cfg(windows)]
use kkvm_platform_windows as system;

fn main() -> ExitCode {
    // Uma falha não pode registrar o evento em curso nem bloquear a captura em stderr.
    std::panic::set_hook(Box::new(|_| {}));
    // Aberto à mão, não há quem lhe diga o que fazer.
    if std::io::stdin().is_terminal() {
        eprintln!(
            "Este programa é uma parte do Kluser KVM e não funciona sozinho. Abra o kluser-kvm."
        );
        return ExitCode::from(2);
    }
    let code = system::run(
        |platform| match kkvm_agent::serve_stdio(platform, end_now) {
            Ok(()) => 0,
            Err(_) => 1,
        },
    );
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

/// Derruba o processo na hora. Um encerramento comum esperaria por relatórios de falha com a entrada ainda
/// capturada.
fn end_now() {
    #[cfg(unix)]
    {
        use rustix::process::{Signal, getpid, kill_process};
        // Só falharia se o processo não existisse mais.
        let _ = kill_process(getpid(), Signal::KILL);
    }
    #[cfg(windows)]
    system::end_process();
}
