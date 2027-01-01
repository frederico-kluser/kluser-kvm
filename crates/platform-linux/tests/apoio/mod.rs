//! Laboratório dos testes: servidor próprio por teste, mãos físicas simuladas e testemunhas.

#![allow(dead_code)]

pub mod compositor;
pub mod desktop;
pub mod janela;
pub mod logind;
pub mod plasma;
pub mod processo;
pub mod x;

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use kkvm_platform::{DeviceError, KeyUsage, LocalSink, Phase, ScrollUnit, Tap, TapState, Verdict};

pub const A: KeyUsage = KeyUsage::keyboard(0x04);
pub const B: KeyUsage = KeyUsage::keyboard(0x05);
pub const SHIFT: KeyUsage = KeyUsage::keyboard(0xE1);
pub const BACKSPACE: KeyUsage = KeyUsage::keyboard(0x2A);
pub const F8: KeyUsage = KeyUsage::keyboard(0x41);
pub const F9: KeyUsage = KeyUsage::keyboard(0x42);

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

/// Bibliotecas do sistema carregadas neste processo, fora as que todo programa em Rust usa.
pub fn libraries() -> Vec<String> {
    let own = ["ld-linux", "libc.so", "libgcc_s.so", "libm.so"];
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
    let names = maps
        .lines()
        // O carregador pode manter seu índice de bibliotecas mapeado no processo.
        .filter(|line| !line.ends_with(" /etc/ld.so.cache"))
        .filter_map(|line| Some(line.rsplit_once('/')?.1));
    names
        .filter(|name| name.contains(".so") && !own.iter().any(|own| name.starts_with(own)))
        .map(str::to_owned)
        .collect()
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

/// Conta o que viu. Consome tudo, até ordem em contrário.
pub struct Recorder {
    sender: Sender<Seen>,
    refusing: AtomicBool,
    busy: Mutex<()>,
    thread: Mutex<Option<std::thread::ThreadId>>,
}

pub struct Log(Receiver<Seen>);

pub fn recorder() -> (Arc<Recorder>, Log) {
    let (sender, receiver) = channel();
    let recorder = Recorder {
        sender,
        refusing: AtomicBool::new(false),
        busy: Mutex::default(),
        thread: Mutex::default(),
    };
    (Arc::new(recorder), Log(receiver))
}

impl Recorder {
    /// Passa a recusar tudo, ou volta a consumir.
    pub fn refuse(&self, refusing: bool) {
        self.refusing.store(refusing, Ordering::SeqCst);
    }

    /// Prende a captura dentro do próximo evento, já contado, até descartar a guarda.
    pub fn busy(&self) -> MutexGuard<'_, ()> {
        self.busy.lock().unwrap()
    }

    fn note(&self, seen: Seen) -> Verdict {
        let here = std::thread::current().id();
        let first = *self.thread.lock().unwrap().get_or_insert(here);
        assert_eq!(first, here, "uma captura fala por uma única thread");
        let verdict = if self.refusing.load(Ordering::SeqCst) {
            Verdict::Pass
        } else {
            Verdict::Swallow
        };
        // Decida antes de avisar. Quem recebeu Engaged já pode chamar busy() para
        // segurar a próxima tecla. Bloquear o próprio Engaged impediria a tecla de chegar.
        let guard = self.busy.try_lock();
        let _ = self.sender.send(seen);
        if guard.is_err() {
            drop(self.busy.lock());
        }
        verdict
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

    /// O próximo acontecimento, se vier a tempo.
    pub fn next(&self, within: Duration) -> Option<Seen> {
        self.0.recv_timeout(within).ok()
    }

    pub fn rest(&self) -> Vec<Seen> {
        self.0.try_iter().collect()
    }
}

/// O que a observação local viu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Local {
    Key(KeyUsage, Phase),
    Stop,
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
    fn stop(&self) {
        let _ = self.0.send(Local::Stop);
    }
    fn session_changed(&self) {
        let _ = self.0.send(Local::SessionChanged);
    }
}

pub struct Percentiles {
    pub p50: Duration,
    /// Com até cem amostras, é a pior delas.
    pub p99: Duration,
}

/// Mostra uma medida no registro do CI, mesmo quando o teste passa.
pub fn report(what: &str, mut spent: Vec<Duration>) -> Percentiles {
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
    Percentiles {
        p50: at(50),
        p99: at(99),
    }
}
