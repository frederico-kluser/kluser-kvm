//! F02: o núcleo não importa interface, codecs, rede, adaptadores ou o sinalizador.

use std::process::Command;

/// Crates do núcleo. Cada um só pode depender, direta ou indiretamente, de outros desta lista.
const CORE: [&str; 7] = [
    "kkvm-wire",
    "kkvm-session",
    "kkvm-input-flow",
    "kkvm-input-map",
    "kkvm-platform",
    "kkvm-guard",
    "kkvm-receiver",
];

#[test]
fn nucleo_so_depende_do_nucleo() {
    // Uma chamada só: se toda dependência de todos pertence ao núcleo, a de cada um também.
    let output = Command::new(env!("CARGO"))
        .args(["tree", "--edges", "normal,build", "--prefix", "depth"])
        .args(["--target", "all", "--offline"])
        .args(CORE.iter().flat_map(|name| ["--package", name]))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo tree");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let tree = String::from_utf8(output.stdout).expect("texto");
    let mut roots = 0;
    for line in tree.lines().filter(|l| !l.is_empty()) {
        let package = line.trim_start_matches(|c: char| c.is_ascii_digit());
        let depth = &line[..line.len() - package.len()];
        roots += usize::from(depth == "0");
        let name = package.split(' ').next().unwrap_or_default();
        assert!(
            CORE.contains(&name),
            "o núcleo não pode depender de {name}:\n{tree}"
        );
    }
    assert_eq!(roots, CORE.len(), "{tree}");
}

#[test]
fn nucleo_proibe_unsafe() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
    for name in CORE {
        let folder = name.trim_start_matches("kkvm-");
        let source = std::fs::read_to_string(format!("{root}/{folder}/src/lib.rs")).expect(name);
        assert!(source.contains("#![forbid(unsafe_code)]"), "{name}");
    }
}
