//! Roda os testes do verificador de publicação, que é escrito em Python para funcionar sem compilar
//! nada na máquina que publica.

use std::path::Path;
use std::process::Command;

#[test]
fn testes_do_verificador() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let works = |name: &&str| {
        let version = Command::new(name).arg("--version").output();
        version.is_ok_and(|output| output.status.success())
    };
    let Some(python) = ["python3", "python"].into_iter().find(works) else {
        assert!(std::env::var_os("CI").is_none(), "o CI precisa de Python 3");
        eprintln!("sem Python 3 neste computador: verificador não testado");
        return;
    };
    let output = Command::new(python)
        .args(["-B", "-m", "unittest", "discover", "-s", "ops/preflight"])
        .env("KKVM_PILOTO", env!("CARGO_BIN_EXE_kluser-kvm-signal"))
        .current_dir(root)
        .output()
        .unwrap();
    let report = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{report}");
    assert!(
        report.contains("Ran ") && !report.contains("Ran 0"),
        "{report}"
    );
}
