//! Temporário: repete os ensaios para achar os que dependem de sorte e roda o clippy, que o CI ainda
//! não aplica ao código de Windows.

use super::*;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

use windows_sys::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_WHEEL;

fn say(line: std::fmt::Arguments<'_>) {
    let _ = writeln!(std::io::stdout().lock(), "SONDA {line}");
}

/// Mantém todos os processadores ocupados enquanto existir.
struct Load(Arc<AtomicBool>);

impl Load {
    fn start(threads: usize) -> Self {
        let over = Arc::new(AtomicBool::new(false));
        for _ in 0..threads {
            let over = Arc::clone(&over);
            spawn(move || {
                while !over.load(Ordering::Relaxed) {
                    std::hint::spin_loop();
                }
            });
        }
        Self(over)
    }
}

impl Drop for Load {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

fn is_child() -> bool {
    std::env::var_os("KKVM_SONDA").is_some()
}

#[test]
fn repete() {
    if !is_disposable() || is_child() {
        return;
    }
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let cpus = std::thread::available_parallelism().map_or(4, usize::from);
    for load in [0, cpus, 2 * cpus] {
        let _load = Load::start(load);
        let mut failures: BTreeMap<String, u32> = BTreeMap::new();
        let mut runs = 0;
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(4 * 60) {
            runs += 1;
            let done = Command::new(std::env::current_exe().unwrap())
                .args(["win::tests", "--skip", "sonda"])
                .env("KKVM_SONDA", "1")
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&done.stdout);
            for line in text.lines().filter(|l| l.starts_with("medida:")) {
                say(format_args!("carga {load}, rodada {runs}: {line}"));
            }
            if done.status.success() {
                continue;
            }
            let failed = text.lines().filter_map(|line| {
                let name = line.strip_prefix("test ")?.strip_suffix(" ... FAILED")?;
                Some(name.to_owned())
            });
            let mut any = false;
            for name in failed {
                any = true;
                *failures.entry(name).or_default() += 1;
            }
            if !any {
                *failures
                    .entry(format!("sem nome: {}", done.status))
                    .or_default() += 1;
            }
            let details = text
                .split_once("failures:")
                .map_or(&*text, |(_, rest)| rest);
            for line in details.lines().filter(|l| !l.trim().is_empty()).take(40) {
                let line: String = line.chars().take(500).collect();
                say(format_args!("carga {load}, rodada {runs}| {line}"));
            }
        }
        say(format_args!(
            "RESUMO com {load} threads ocupadas em {cpus} processadores: {runs} rodadas, falhas {failures:?}"
        ));
    }
}

/// Percorre os ensaios que esperam uma pessoa, com entrada simulada no lugar dela.
#[test]
fn sem_ninguem() {
    if !is_disposable() || is_child() {
        return;
    }
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    see_real_pixels();
    let witness = Witness::open(200, 600);
    witness.show();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["fisico", "--ignored", "--nocapture", "--test-threads=1"])
        .env("KKVM_SONDA", "1")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let lines = BufReader::new(child.stdout.take().unwrap()).lines();
    for line in lines.map_while(Result::ok) {
        say(format_args!("FISICO {line}"));
        if line.contains("1. Aperte") {
            sleep(Duration::from_millis(500));
            strike(SCAN_F8, false);
        }
        if line.contains("Experimente") {
            sleep(Duration::from_millis(500));
            paced(2_000, 1_000, |i| nudge(if i % 2 == 0 { 3 } else { -3 }, 0));
            strike(SCAN_A, false);
            let wheel = sys::mouse_input(0, 0, 120, MOUSEEVENTF_WHEEL, OTHER);
            sys::send(&[wheel]);
            strike(SCAN_F8, false);
        }
        if line.contains("3. Confira") {
            say(format_args!(
                "FISICO janela durante o controle: {:x?}",
                witness.take()
            ));
        }
        if line.contains("Por 10 s") {
            sleep(Duration::from_millis(500));
            for phase in [true, false, true, false] {
                sys::send(&[key(SCAN_A, false, phase, FINGER)]);
            }
        }
    }
    say(format_args!("FISICO {}", child.wait().unwrap()));
}

#[test]
fn clippy() {
    if !is_disposable() || is_child() {
        return;
    }
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let done = Command::new(env!("CARGO"))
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
    say(format_args!("CLIPPY {}\n{text}", done.status));
}
