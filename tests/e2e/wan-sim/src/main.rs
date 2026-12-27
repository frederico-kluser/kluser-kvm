//! A conexão pela internet entre duas casas, com NAT, firewall e um servidor TURN de verdade entre elas.
//!
//! Cada computador, roteador e servidor é um espaço de rede deste Linux, e o servidor é o `coturn` do sistema.
//! Nada sai daqui: o laboratório inteiro vive em um espaço sem ligação com a rede da máquina, e o sistema apaga
//! tudo quando o último processo dele termina.

#![forbid(unsafe_code)]

use std::process::ExitCode;

#[cfg(target_os = "linux")]
mod lab;
#[cfg(target_os = "linux")]
mod network;
#[cfg(target_os = "linux")]
mod relay;
#[cfg(target_os = "linux")]
mod scenes;
#[cfg(target_os = "linux")]
mod side;
#[cfg(target_os = "linux")]
mod talk;

#[cfg(target_os = "linux")]
fn main() -> ExitCode {
    let argument = std::env::args().nth(1);
    let done = match argument.as_deref() {
        Some("--rodar") => lab::isolate("--cenas"),
        Some("--renovar") => lab::isolate("--sessao-longa"),
        // Daqui para baixo, quem chama é o próprio laboratório.
        Some("--cenas") => lab::run(scenes::run),
        Some("--sessao-longa") => lab::run(scenes::renew),
        Some("--lado") => side::run(),
        _ => Err("Este laboratório cria redes de mentira e precisa de root. Ele não toca na rede desta \
            máquina.\n\n    sudo kkvm-wan-sim --rodar     todas as cenas\n    sudo kkvm-wan-sim --renovar   uma \
            sessão de onze minutos por relay\n\nSão precisos `ip`, `nft`, `unshare`, `setpriv` e `turnserver`. \
            Com KKVM_RELATORIO, o resultado vai também para esse arquivo."
            .into()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn main() -> ExitCode {
    eprintln!("Este laboratório é feito de espaços de rede, que só existem no Linux.");
    ExitCode::FAILURE
}
