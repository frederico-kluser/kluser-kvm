//! Só no ramo de ensaio: roda outros comandos do Cargo no Windows. Nunca é integrado.

use std::io::Write;
use std::process::Command;

fn run(what: &str, target: &str) {
    let status = Command::new(env!("CARGO"))
        .args(what.split_whitespace())
        .env("CARGO_TARGET_DIR", format!("{}/../../target/{target}", env!("CARGO_MANIFEST_DIR")))
        .env("CARGO_PROFILE_RELEASE_DEBUG", "0")
        .output()
        .expect("cargo");
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "==== cargo {what}: {}", status.status);
    let _ = out.write_all(&status.stdout);
    let _ = out.write_all(&status.stderr);
    let _ = writeln!(out, "==== fim de cargo {what}");
}

#[test]
fn extra() {
    for item in include_str!("extra.txt").lines().filter(|line| !line.trim().is_empty()) {
        let (target, what) = item.split_once(':').expect("destino:comando");
        run(what.trim(), target.trim());
    }
}
