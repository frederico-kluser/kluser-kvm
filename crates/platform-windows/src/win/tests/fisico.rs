//! Ensaios que precisam de alguém diante do computador. Nem o CI os roda.
//!
//! ```text
//! KKVM_ENSAIO_REAL=1 cargo test -p kkvm-platform-windows fisico -- --ignored --nocapture --test-threads=1
//! ```
//!
//! O resultado traz só contagens e tempos, nunca as teclas nem as posições.

use super::*;

use std::sync::OnceLock;
use std::sync::atomic::AtomicU32;

use kkvm_guard::{ExitCause, Gate, Rehearsal};
use kkvm_platform::{Capture, LocalSink, LocalWatch, Purpose};

use super::captura::start;
use crate::win::observer::KeyboardWatch;

/// A guarda de verdade, contando o que passa por ela.
struct Counted {
    gate: Arc<Gate>,
    /// Teclas, botões e rolagens.
    counts: [AtomicU32; 3],
    moves: Mutex<Vec<Instant>>,
    /// Onde o ponteiro estava no primeiro movimento consumido, e se saiu de lá durante algum outro.
    home: OnceLock<Option<(i32, i32)>>,
    strayed: AtomicBool,
    state: Mutex<Option<TapState>>,
}

impl Counted {
    fn count(&self, which: usize) {
        self.counts[which].fetch_add(1, Ordering::Relaxed);
    }
}

impl Tap for Counted {
    fn key(&self, key: KeyUsage, phase: Phase, repeat: Option<bool>) -> Verdict {
        self.count(0);
        self.gate.key(key, phase, repeat)
    }
    fn button(&self, button: u8, phase: Phase) -> Verdict {
        self.count(1);
        self.gate.button(button, phase)
    }
    fn motion(&self, dx: i32, dy: i32) -> Verdict {
        let verdict = self.gate.motion(dx, dy);
        if verdict == Verdict::Swallow {
            self.moves.lock().unwrap().push(Instant::now());
            let here = sys::cursor();
            if *self.home.get_or_init(|| here) != here {
                self.strayed.store(true, Ordering::Relaxed);
            }
        }
        verdict
    }
    fn scroll(&self, dx: i32, dy: i32, unit: ScrollUnit) -> Verdict {
        self.count(2);
        self.gate.scroll(dx, dy, unit)
    }
    fn unmapped(&self) -> Verdict {
        self.gate.unmapped()
    }
    fn state(&self, state: TapState) {
        *self.state.lock().unwrap() = Some(state);
        self.gate.state(state);
    }
}

#[test]
#[ignore = "precisa de alguém no teclado e no mouse"]
fn fisico_controle() {
    if !is_allowed() {
        return;
    }
    see_real_pixels();
    let _limit = Limit::start();
    let (gate, mut reader) = Gate::new(F8);
    assert!(gate.rehearse());
    let mut capture = start(Purpose::Rehearsal, F8, Arc::clone(&gate) as _).expect("ensaio");
    println!("1. Aperte e solte F8.");
    let limit = Instant::now() + Duration::from_secs(20);
    while gate.rehearsal() != Rehearsal::Proven && Instant::now() < limit {
        sleep(Duration::from_millis(20));
    }
    capture.stop();
    assert!(gate.finish_rehearsal(), "F8 não chegou");

    println!("2. Por 20 s, digite, clique, role e mova: nada deve agir aqui.");
    println!("   F8 encerra antes. Experimente também Win+L e outros atalhos.");
    let tap = Arc::new(Counted {
        gate: Arc::clone(&gate),
        counts: Default::default(),
        moves: Mutex::new(Vec::with_capacity(200_000)),
        home: OnceLock::new(),
        strayed: AtomicBool::new(false),
        state: Mutex::default(),
    });
    gate.expect_capture();
    let mut capture = start(Purpose::Control, F8, Arc::clone(&tap) as _).expect("captura");
    eventually("nada pressionado", || capture.is_neutral());
    assert!(gate.engage(), "{:?}", gate.capture_ended());
    let started = Instant::now();
    while gate.exit_cause().is_none() {
        reader.wait(Duration::from_millis(20), &mut |_| {});
        if started.elapsed() > Duration::from_secs(20) {
            gate.disengage(ExitCause::Requested);
        }
    }
    capture.release();
    let lasted = started.elapsed().as_millis();
    capture.stop();
    gate.reset();

    let [keys, clicks, wheel] = tap.counts.each_ref().map(|n| n.load(Ordering::Relaxed));
    let moves = tap.moves.lock().unwrap();
    report(format_args!(
        "encerrou em {lasted} ms por {:?}, com a captura em {:?}; ponteiro parado: {}",
        gate.exit_cause(),
        tap.state.lock().unwrap(),
        !tap.strayed.load(Ordering::Relaxed)
    ));
    report(format_args!(
        "teclas {keys}, botões {clicks}, rolagens {wheel}, movimentos {}, sem equivalente {}",
        moves.len(),
        gate.unmapped_count()
    ));
    if moves.len() > 1 {
        let gaps = moves.windows(2).map(|pair| pair[1] - pair[0]).collect();
        report(format_args!(
            "intervalo entre movimentos: {}",
            percentiles(gaps)
        ));
    }
    println!("3. Confira: teclado, mouse e atalhos funcionam, e nada ficou preso.");
}

/// Conta descidas e subidas.
#[derive(Default)]
struct Tally([AtomicU32; 2]);

impl LocalSink for Tally {
    fn key(&self, _: KeyUsage, phase: Phase) -> Verdict {
        self.0[usize::from(phase == Phase::Up)].fetch_add(1, Ordering::Relaxed);
        Verdict::Pass
    }
    fn stop(&self) {
        unreachable!("o Windows sempre diz a tecla");
    }
    fn session_changed(&self) {
        println!("a observação terminou: sessão trocada ou gancho perdido");
    }
}

#[test]
#[ignore = "precisa de alguém no teclado"]
fn fisico_observacao() {
    if !is_allowed() {
        return;
    }
    let _limit = Limit::start();
    let tally = Arc::new(Tally::default());
    let mut watch = KeyboardWatch::default();
    watch.start(Arc::clone(&tally) as _).expect("observação");
    println!("Por 10 s, digite algo em outro programa e solte tudo no fim.");
    sleep(Duration::from_secs(10));
    watch.stop();
    let [down, up] = tally.0.each_ref().map(|n| n.load(Ordering::Relaxed));
    report(format_args!("descidas {down}, subidas {up}"));
    assert!(down > 0 && down == up);
}
