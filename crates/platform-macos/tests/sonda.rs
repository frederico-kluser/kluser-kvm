//! Sonda temporária do runner. Sai antes da revisão.

fn main() {
    if !cfg!(target_os = "macos") || std::env::var_os("GITHUB_ACTIONS").is_none() {
        return;
    }
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/sonda");
    let status = std::process::Command::new("bash")
        .arg(format!("{dir}/tudo.sh"))
        .current_dir(dir)
        .status();
    println!("sonda: {status:?}");
}
