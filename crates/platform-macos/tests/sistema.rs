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
    let compile = |name: &str| {
        let program = std::env::temp_dir().join(name);
        let source = format!("{}/tests/{name}.m", env!("CARGO_MANIFEST_DIR"));
        let helper = Command::new("clang")
            .args(["-fobjc-arc", "-framework", "Cocoa", "-framework", "IOKit"])
            .args(["-Wno-deprecated-declarations", "-o"])
            .args([program.as_os_str(), source.as_ref()])
            .status();
        println!("=== auxiliar {name}: {helper:?}");
        program
    };
    let screens = compile("telas");
    let shortcuts = compile("atalhos");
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
    run("x-janelas");
    let fingers = Command::new(examples.join("ensaio"))
        .arg("x-dedos")
        .env("KKVM_ENSAIO_SEGUIDO", "1")
        .spawn();
    run("pessoa");
    let _ = fingers.and_then(|mut f| f.wait());
    let good = [lint.is_ok_and(|s| s.success()), run("todos"), run("editor")];
    println!("=== editor no ritmo de uma pessoa");
    let paced = Command::new(examples.join("ensaio"))
        .arg("editor")
        .env("KKVM_ENSAIO_SEGUIDO", "1")
        .env("KKVM_RITMO", "20")
        .status();
    println!("=== editor no ritmo de uma pessoa: {paced:?}");
    let note = std::env::temp_dir().join("nota.txt");
    std::fs::write(&note, "nota").expect("nota");
    let open = Command::new("open")
        .args(["-a", "TextEdit"])
        .arg(&note)
        .status();
    std::thread::sleep(std::time::Duration::from_secs(4));
    println!("=== atalhos do sistema ({open:?})");
    let probed = Command::new(&shortcuts).status();
    let _ = Command::new("pkill").args(["-x", "TextEdit"]).status();
    println!("=== atalhos do sistema: {probed:?}");
    let window = examples.with_file_name("kkvm-lab-window");
    let window = Command::new(window)
        .args(["--segundos", "100"])
        .stdout(std::process::Stdio::null())
        .spawn();
    std::thread::sleep(std::time::Duration::from_secs(3));
    let probed = Command::new(&shortcuts).arg("janela").status();
    println!("=== atalhos com a janela de ensaio na frente: {probed:?}");
    let _ = window.and_then(|mut w| w.kill().and_then(|()| w.wait()));
    for name in ["x-atalhos", "x-tela-apagada"] {
        run(name);
    }
    if good == [true; 3] {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
