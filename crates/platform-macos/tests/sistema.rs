//! PROVISÓRIO: roda os ensaios no runner descartável do GitHub. Sai antes da revisão.

use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let disposable = std::env::var("RUNNER_ENVIRONMENT").is_ok_and(|v| v == "github-hosted");
    if !cfg!(target_os = "macos") || !disposable {
        println!("pulado: só roda no runner descartável do macOS");
        return ExitCode::SUCCESS;
    }
    let cargo = |args: &[&str]| {
        let status = Command::new("cargo").args(args).status();
        println!("=== {args:?}: {status:?}");
        status.is_ok_and(|s| s.success())
    };
    let here = std::env::current_exe().expect("caminho do teste");
    let examples = here.ancestors().nth(2).expect("pasta").join("examples");
    let run = |name: &str| {
        println!("=== {name}");
        let status = Command::new(examples.join("ensaio"))
            .arg(name)
            .env("KKVM_ENSAIO_SEGUIDO", "1")
            .status();
        println!("=== {name}: {status:?}");
        status.is_ok_and(|s| s.success())
    };
    let good = [
        cargo(&["build", "--locked", "-p", "kkvm-lab-window"]),
        cargo(&[
            "clippy",
            "--locked",
            "-p",
            "kkvm-platform-macos",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ]),
        run("todos"),
        run("editor"),
    ];
    if good.contains(&false) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
