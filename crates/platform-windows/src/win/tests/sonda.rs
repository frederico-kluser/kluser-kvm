//! Temporário: repete os ensaios para achar os que dependem de sorte, mede `SetCursorPos` e roda o
//! clippy, que o CI ainda não aplica ao código de Windows.

use super::*;

use std::collections::BTreeMap;
use std::process::Command;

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

#[test]
fn ponteiro() {
    if !is_disposable() || is_child() {
        return;
    }
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    see_real_pixels();
    for (absolute, load) in [(false, 0), (true, 0), (false, 8), (true, 8)] {
        let _load = Load::start(load);
        let (mut refused, mut late, mut never) = (0, 0, 0);
        let mut worst = Duration::ZERO;
        for step in 0..4_000 {
            let target = (300 + step % 200, 300 + step % 90);
            let before = sys::cursor();
            nudge(1, 0);
            let moved = sys::cursor();
            let ok = if absolute {
                sys::send(&[sys::move_to_pixel(target.0, target.1, sys::OWN)]) as i32
            } else {
                // SAFETY: só move o ponteiro.
                unsafe { SetCursorPos(target.0, target.1) }
            };
            let started = Instant::now();
            let first = sys::cursor();
            refused += u32::from(ok == 0);
            if first == Some(target) {
                continue;
            }
            late += 1;
            while sys::cursor() != Some(target) && started.elapsed() < Duration::from_millis(50) {
                std::hint::spin_loop();
            }
            if sys::cursor() == Some(target) {
                worst = worst.max(started.elapsed());
            } else {
                never += 1;
            }
            if late <= 5 {
                say(format_args!(
                    "passo {step}: antes {before:?}, movido {moved:?}, pedido {target:?}, lido \
                     {first:?}, ok {ok}, depois {:?}",
                    sys::cursor()
                ));
            }
        }
        say(format_args!(
            "PONTEIRO por SendInput absoluto: {absolute}, carga {load}: recusas {refused}, tardios \
             {late}, nunca {never}, pior espera {worst:?}"
        ));
    }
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
