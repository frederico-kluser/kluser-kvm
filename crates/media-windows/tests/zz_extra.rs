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

/// Estraga o código de propósito, um ponto por vez, e vê se algum ensaio percebe.
#[test]
fn zz_mutate() {
    let folder = env!("CARGO_MANIFEST_DIR");
    let Ok(list) = std::fs::read_to_string(format!("{folder}/tests/mutations.txt")) else {
        return;
    };
    for item in list.split("@@ ").skip(1) {
        let (head, rest) = item.split_once("\n<<<\n").expect("cabeçalho");
        let mut head = head.split('|').map(str::trim);
        let (name, file) = (head.next().expect("nome"), head.next().expect("arquivo"));
        let filters: Vec<&str> = head.next().unwrap_or_default().split_whitespace().collect();
        let (from, rest) = rest.split_once("\n===\n").expect("antes");
        let (to, _) = rest.split_once(">>>").expect("depois");
        let to = to.strip_suffix('\n').unwrap_or(to);
        let path = format!("{folder}/{file}");
        let before = std::fs::read_to_string(&path).expect(file);
        if before.matches(from).count() != 1 {
            println!("medida: mutação {name}: {} lugares", before.matches(from).count());
            continue;
        }
        std::fs::write(&path, before.replace(from, to)).expect("escrever");
        let started = std::time::Instant::now();
        let cargo = |args: &[&str]| {
            Command::new(env!("CARGO"))
                .args(["test", "--locked", "-p", "kkvm-media-windows", "--lib"])
                .args(args)
                .output()
                .expect("cargo")
        };
        let build = cargo(&["--no-run"]);
        let verdict = if build.status.success() {
            let run = cargo(&[&["--", "--test-threads=1"][..], &filters].concat());
            let out = String::from_utf8_lossy(&run.stdout).into_owned();
            // Com as mensagens na hora, o resultado de cada um pode ficar em outra linha. A lista do fim não.
            let mut failed: Vec<&str> = out
                .lines()
                .filter_map(|line| line.strip_prefix("    "))
                .filter(|line| line.contains("::") && !line.contains(' '))
                .collect();
            failed.sort_unstable();
            failed.dedup();
            let ran = out.lines().filter(|line| line.starts_with("test win") || line.starts_with("test ")).count();
            match run.status.success() {
                true => format!("SOBREVIVEU a {ran} ensaios"),
                false => format!("notada por {failed:?} ({})", run.status),
            }
        } else {
            let text = String::from_utf8_lossy(&build.stderr).into_owned();
            let line = text.lines().find(|line| line.starts_with("error")).unwrap_or("?").to_owned();
            format!("não compila: {line}")
        };
        std::fs::write(&path, before).expect("devolver");
        println!("medida: mutação {name}: {verdict} em {:.0?}", started.elapsed());
    }
}
