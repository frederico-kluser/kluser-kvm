//! Janela do Kluser KVM e subcomandos de linha de comando.

// No Windows, abrir pelo menu Iniciar não mostra um console.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod args;
mod console;
mod folder;
mod start;
mod window;

use std::process::ExitCode;

use args::Task;

fn main() -> ExitCode {
    // A mensagem padrão de pânico pode conter dados da sessão.
    std::panic::set_hook(Box::new(|_| eprintln!("falhas internas: 1")));
    let args = match args::parse(std::env::args_os().skip(1)) {
        Ok(args) => args,
        Err(problem) => {
            console::attach();
            eprintln!("{problem}\n\n{}", args::HELP);
            return ExitCode::from(2);
        }
    };
    match args.task {
        Task::Help => {
            console::attach();
            println!("{}", args::HELP);
        }
        Task::Version => {
            console::attach();
            println!("Kluser KVM {}", kkvm_ui::version());
        }
        Task::Report => {
            console::attach();
            return match start::report() {
                Ok(report) => {
                    println!("{report}");
                    ExitCode::SUCCESS
                }
                Err(problem) => {
                    eprintln!("{problem}");
                    ExitCode::FAILURE
                }
            };
        }
        Task::Window => return window::open(args.folder),
    }
    ExitCode::SUCCESS
}
