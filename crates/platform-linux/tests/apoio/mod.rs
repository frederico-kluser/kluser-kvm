//! Laboratório dos testes: servidor próprio por teste, mãos físicas simuladas e testemunhas.

#![allow(dead_code)]

pub mod compositor;
pub mod desktop;
pub mod janela;
pub mod logind;
pub mod pipe;
pub mod x;

use std::io::Write;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use kkvm_platform::{
    DeviceError, InjectError, Injector, KeyUsage, LocalSink, Monitor, Phase, RepeatOwner,
    ScrollUnit, Tap, TapState, Verdict,
};

pub const A: KeyUsage = KeyUsage::keyboard(0x04);
pub const B: KeyUsage = KeyUsage::keyboard(0x05);
pub const SHIFT: KeyUsage = KeyUsage::keyboard(0xE1);
pub const F8: KeyUsage = KeyUsage::keyboard(0x41);

/// Folga para uma máquina de CI ocupada. Nenhum teste passa por esperar menos.
pub const PATIENCE: Duration = Duration::from_secs(20);

/// Falta de ferramenta é falha no CI e aviso fora dele.
pub fn missing(tool: &str) -> bool {
    assert!(
        std::env::var_os("CI").is_none(),
        "{tool} não está instalado neste CI"
    );
    eprintln!("teste pulado: {tool} não está instalado");
    true
}

/// Agora, em microssegundos do relógio que o compositor usa.
pub fn monotonic() -> u64 {
    let now = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    now.tv_sec as u64 * 1_000_000 + now.tv_nsec as u64 / 1_000
}

pub fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < PATIENCE, "não aconteceu a tempo: {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// O que chegou a um [`Tap`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    Key(KeyUsage, Phase, Option<bool>),
    Button(u8, Phase),
    Motion(i32, i32),
    Scroll(i32, i32, ScrollUnit),
    Unmapped,
    State(TapState),
}

/// Consome tudo e conta o que viu.
pub struct Recorder {
    sender: Sender<Seen>,
    thread: std::sync::Mutex<Option<std::thread::ThreadId>>,
}

pub struct Log(Receiver<Seen>);

pub fn recorder() -> (Arc<Recorder>, Log) {
    let (sender, receiver) = channel();
    let recorder = Recorder {
        sender,
        thread: Default::default(),
    };
    (Arc::new(recorder), Log(receiver))
}

impl Recorder {
    fn note(&self, seen: Seen) -> Verdict {
        let here = std::thread::current().id();
        let first = *self.thread.lock().unwrap().get_or_insert(here);
        assert_eq!(first, here, "uma captura fala por uma única thread");
        let _ = self.sender.send(seen);
        Verdict::Swallow
    }
}

impl Tap for Recorder {
    fn key(&self, key: KeyUsage, phase: Phase, repeat: Option<bool>) -> Verdict {
        self.note(Seen::Key(key, phase, repeat))
    }
    fn button(&self, button: u8, phase: Phase) -> Verdict {
        self.note(Seen::Button(button, phase))
    }
    fn motion(&self, dx: i32, dy: i32) -> Verdict {
        self.note(Seen::Motion(dx, dy))
    }
    fn scroll(&self, dx: i32, dy: i32, unit: ScrollUnit) -> Verdict {
        self.note(Seen::Scroll(dx, dy, unit))
    }
    fn unmapped(&self) -> Verdict {
        self.note(Seen::Unmapped)
    }
    fn state(&self, state: TapState) {
        self.note(Seen::State(state));
    }
}

impl Log {
    /// Tudo até `last`, inclusive.
    pub fn until(&self, last: Seen) -> Vec<Seen> {
        let deadline = Instant::now() + PATIENCE;
        let mut seen = Vec::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.0.recv_timeout(left) {
                Ok(event) => {
                    seen.push(event);
                    if event == last {
                        return seen;
                    }
                }
                Err(_) => panic!("{last:?} não chegou; antes veio {seen:?}"),
            }
        }
    }

    pub fn engaged(&self) {
        assert_eq!(
            self.until(Seen::State(TapState::Engaged)).len(),
            1,
            "nada antes de estar ativa"
        );
    }

    pub fn lost(&self) -> DeviceError {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.0.recv_timeout(left) {
                Ok(Seen::State(TapState::Lost(error))) => return error,
                Ok(_) => {}
                Err(_) => panic!("a perda não foi avisada"),
            }
        }
    }

    pub fn rest(&self) -> Vec<Seen> {
        self.0.try_iter().collect()
    }
}

/// O que a observação local viu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Local {
    Key(KeyUsage, Phase),
    SessionChanged,
}

pub struct Witness(Sender<Local>);

pub fn witness() -> (Arc<Witness>, Receiver<Local>) {
    let (sender, receiver) = channel();
    (Arc::new(Witness(sender)), receiver)
}

impl LocalSink for Witness {
    fn key(&self, key: KeyUsage, phase: Phase) -> Verdict {
        let _ = self.0.send(Local::Key(key, phase));
        Verdict::Pass
    }
    fn session_changed(&self) {
        let _ = self.0.send(Local::SessionChanged);
    }
}

/// O receptor pede um tipo concreto, e a plataforma entrega uma caixa.
pub struct Boxed(pub Box<dyn Injector>);

impl Injector for Boxed {
    fn repeat(&self) -> RepeatOwner {
        self.0.repeat()
    }
    fn key(&mut self, key: KeyUsage, phase: Phase, repeat: bool) -> Result<(), InjectError> {
        self.0.key(key, phase, repeat)
    }
    fn button(&mut self, button: u8, phase: Phase) -> Result<(), InjectError> {
        self.0.button(button, phase)
    }
    fn move_by(&mut self, dx: i64, dy: i64) -> Result<(), InjectError> {
        self.0.move_by(dx, dy)
    }
    fn move_to(&mut self, monitor: u8, x: u32, y: u32) -> Result<(), InjectError> {
        self.0.move_to(monitor, x, y)
    }
    fn scroll(&mut self, dx: i32, dy: i32, unit: ScrollUnit) -> Result<(), InjectError> {
        self.0.scroll(dx, dy, unit)
    }
    fn flush(&mut self) -> Result<(), InjectError> {
        self.0.flush()
    }
    fn held_locally(&mut self, key: KeyUsage) -> Option<bool> {
        self.0.held_locally(key)
    }
    fn monitors(&mut self) -> Vec<Monitor> {
        self.0.monitors()
    }
}

/// Mostra uma medida no registro do CI, mesmo quando o teste passa, e devolve o percentil 99.
pub fn report(what: &str, mut spent: Vec<Duration>) -> Duration {
    spent.sort_unstable();
    let at = |percent: usize| spent[(spent.len() * percent / 100).min(spent.len() - 1)];
    // A captura de saída dos testes só vale para as macros.
    let _ = writeln!(
        std::io::stderr(),
        "MEDIDA {what}: {} amostras, p50 {:?}, p99 {:?}, máximo {:?}",
        spent.len(),
        at(50),
        at(99),
        spent[spent.len() - 1],
    );
    at(99)
}
