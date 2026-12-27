#![cfg(windows)]
//! Temporário: roda o clippy no código de Windows, que o CI ainda não confere.

#[test]
fn clippy() {
    if std::env::var_os("GITHUB_ACTIONS").is_none() {
        return;
    }
    let done = std::process::Command::new(env!("CARGO"))
        .args([
            "clippy",
            "-p",
            "kkvm-platform-windows",
            "--all-targets",
            "--locked",
        ])
        .args(["--", "-D", "warnings"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&done.stderr);
    println!("CLIPPY {}\n{text}", done.status);
    assert!(done.status.success());
}
