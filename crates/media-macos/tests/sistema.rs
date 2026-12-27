//! PROVISÓRIO: sonda o runner descartável do GitHub. Sai antes da revisão.

use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let disposable = std::env::var("RUNNER_ENVIRONMENT").is_ok_and(|v| v == "github-hosted");
    if !cfg!(target_os = "macos") || !disposable {
        println!("pulado: só roda no runner descartável do macOS");
        return ExitCode::SUCCESS;
    }
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/sonda/sonda.sh");
    let status = Command::new("bash").arg(script).status();
    println!("=== sonda: {status:?}");
    ExitCode::SUCCESS
}
