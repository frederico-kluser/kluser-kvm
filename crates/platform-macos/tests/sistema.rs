//! PROVISÓRIO: roda os ensaios no runner descartável do GitHub. Sai antes da revisão.

use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let disposable = std::env::var("RUNNER_ENVIRONMENT").is_ok_and(|v| v == "github-hosted");
    if !cfg!(target_os = "macos") || !disposable {
        println!("pulado: só roda no runner descartável do macOS");
        return ExitCode::SUCCESS;
    }
    let built = Command::new(env!("CARGO"))
        .args(["build", "--locked", "-p", "kkvm-lab-window"])
        .status();
    assert!(built.is_ok_and(|s| s.success()), "a janela não compilou");
    let here = std::env::current_exe().expect("caminho do teste");
    let examples = here.ancestors().nth(2).expect("pasta").join("examples");
    let screens = std::env::temp_dir().join("telas");
    let helper = Command::new("clang")
        .args(["-fobjc-arc", "-framework", "Cocoa", "-o"])
        .arg(&screens)
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/telas.m"))
        .status();
    println!("=== auxiliar de telas: {helper:?}");
    let run = |name: &str| {
        println!("=== {name}");
        let status = Command::new(examples.join("ensaio"))
            .arg(name)
            .env("KKVM_ENSAIO_SEGUIDO", "1")
            .env("KKVM_TELAS", &screens)
            .status();
        println!("=== {name}: {status:?}");
        status.is_ok_and(|s| s.success())
    };
    let lint = Command::new("cargo")
        .args(["clippy", "--locked", "-p", "kkvm-platform-macos"])
        .args(["--all-targets", "--", "-D", "warnings"])
        .status();
    println!("=== clippy no macOS: {lint:?}");
    run("x-trava");
    let fingers = Command::new(examples.join("ensaio"))
        .arg("x-dedos")
        .env("KKVM_ENSAIO_SEGUIDO", "1")
        .spawn();
    run("pessoa");
    let _ = fingers.and_then(|mut f| f.wait());
    let good = [lint.is_ok_and(|s| s.success()), run("todos"), run("editor")];
    for name in [
        "x-atalhos",
        "x-caps",
        "x-midia",
        "x-sem-permissao",
        "x-geometria",
        "x-telas",
        "x-tela-apagada",
        "x-bloqueio",
    ] {
        run(name);
    }
    if good == [true; 3] {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
