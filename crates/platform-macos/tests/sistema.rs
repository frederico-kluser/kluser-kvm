//! Roda os ensaios de `examples/ensaio` no runner descartável do GitHub.
//!
//! Em qualquer outro lugar não faz nada: eles mexem no teclado e no mouse de quem estiver usando o
//! computador, e por isso só rodam à mão.

use std::path::Path;
use std::process::{Command, ExitCode};

const SCENARIOS: [&str; 7] = [
    "captura",
    "senha",
    "travado",
    "morte",
    "aplicacao",
    "presa",
    "parada",
];

fn main() -> ExitCode {
    if !cfg!(target_os = "macos") || std::env::var_os("GITHUB_ACTIONS").is_none() {
        println!("pulado: só roda no runner descartável do macOS");
        return ExitCode::SUCCESS;
    }
    let built = Command::new(env!("CARGO"))
        .args(["build", "--locked", "-p", "kkvm-lab-window"])
        .status();
    assert!(
        built.is_ok_and(|s| s.success()),
        "a janela de ensaio não compilou"
    );
    let here = std::env::current_exe().expect("caminho do teste");
    let examples = here
        .ancestors()
        .nth(2)
        .expect("pasta de compilação")
        .join("examples");
    let failed: Vec<&str> = SCENARIOS
        .into_iter()
        .filter(|name| !passes(&examples, name))
        .collect();
    if failed.is_empty() {
        ExitCode::SUCCESS
    } else {
        println!("FALHARAM: {failed:?}");
        ExitCode::FAILURE
    }
}

fn passes(examples: &Path, name: &str) -> bool {
    println!("--- {name}");
    Command::new(examples.join("ensaio"))
        .arg(name)
        .env("KKVM_ENSAIO_SEGUIDO", "1")
        .status()
        .expect("os exemplos são compilados junto com os testes")
        .success()
}
