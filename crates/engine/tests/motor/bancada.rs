//! Dois computadores completos em um só: a rede é a de verdade, pelo endereço local, e o teclado, o mouse e
//! os aplicativos são simulados.

use std::io::{self, PipeWriter};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use kkvm_engine::{Command, Config, Engine, Launcher, Outcome, Settings, Snapshot, Spawned, Stage};
use kkvm_identity::Identity;
use kkvm_ipc::Rehearsal;
use kkvm_lab::{Desk, Seen};
use kkvm_net::Interface;
use kkvm_pairing::{Peer, TrustStore};
use kkvm_platform::{Held, KeyUsage, Phase};
use kkvm_session::{Grants, Limits, PeerId};
use kkvm_wire::PointerMode;

pub const EXIT: KeyUsage = KeyUsage::keyboard(0x41);
pub const A: KeyUsage = KeyUsage::keyboard(0x04);
pub const SHIFT: KeyUsage = KeyUsage::keyboard(0xE1);

pub const INPUT: Grants = Grants {
    input: true,
    video: false,
};

const MS: Duration = Duration::from_millis(1);
/// Folga para uma máquina ocupada. Os prazos exatos são conferidos em tempo virtual, em outros ensaios.
const PATIENCE: Duration = Duration::from_secs(20);

type Output = Arc<Mutex<Option<PipeWriter>>>;

/// O processo de entrada mais recente de um lado.
#[derive(Clone)]
struct Process {
    desk: Desk,
    output: Output,
}

impl Process {
    /// Morre sem se despedir.
    fn kill(&self) {
        self.desk.kill();
        self.output
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
    }
}

/// Inicia o processo de entrada como threads deste, sobre o computador simulado.
struct Threads {
    desk: Desk,
    current: Arc<Mutex<Option<Process>>>,
}

impl Launcher for Threads {
    fn launch(&self) -> io::Result<Spawned> {
        let (order_in, order_out) = io::pipe()?;
        let (mut from_agent, event_out) = io::pipe()?;
        let (event_in, to_panel) = io::pipe()?;
        let process = Process {
            desk: self.desk.process(),
            output: Arc::new(Mutex::new(Some(to_panel))),
        };
        let platform = process.desk.platform();
        std::thread::spawn(move || kkvm_agent::serve(platform, order_in, event_out, || {}));
        let output = Arc::clone(&process.output);
        std::thread::spawn(move || {
            let mut chunk = [0; 4_096];
            while let Ok(n) = io::Read::read(&mut from_agent, &mut chunk)
                && n > 0
            {
                let mut output = output.lock().unwrap_or_else(PoisonError::into_inner);
                let Some(output) = output.as_mut() else {
                    return;
                };
                if io::Write::write_all(output, &chunk[..n]).is_err() {
                    return;
                }
            }
            output.lock().unwrap_or_else(PoisonError::into_inner).take();
        });
        *self.current.lock().unwrap_or_else(PoisonError::into_inner) = Some(process.clone());
        Ok(Spawned {
            orders: Box::new(order_out),
            events: Box::new(event_in),
            kill: Box::new(move || process.kill()),
        })
    }
}

/// Um computador: o motor, a mesa e uma interface que só mantém o motor vivo.
pub struct Side {
    engine: Option<Arc<Engine>>,
    pub desk: Desk,
    pub id: PeerId,
    process: Arc<Mutex<Option<Process>>>,
    /// Enquanto for falso, a interface está travada.
    pub awake: Arc<AtomicBool>,
    /// Se a rede escolhida existe.
    pub network: Arc<AtomicBool>,
}

impl Side {
    pub fn new(name: &str) -> Self {
        Self::with(name, Identity::ephemeral(), &[], Limits::default())
    }

    fn with(name: &str, identity: Identity, known: &[(PeerId, &str)], limits: Limits) -> Self {
        let id = identity.id();
        let mut peers = TrustStore::in_memory(id);
        for (id, nickname) in known {
            peers
                .add(Peer {
                    id: *id,
                    nickname: (*nickname).into(),
                    hint: None,
                    paired_at: 0,
                })
                .expect("par");
        }
        let mut settings = Settings::default();
        settings.set_nickname(name);
        let desk = Desk::new();
        let process = Arc::default();
        let launcher = Threads {
            desk: desk.clone(),
            current: Arc::clone(&process),
        };
        let network = Arc::new(AtomicBool::new(true));
        let connected = Arc::clone(&network);
        let engine = Engine::start(Config {
            networks: Arc::new(move || match connected.load(Ordering::Relaxed) {
                true => vec![Interface::loopback()],
                false => Vec::new(),
            }),
            // Cada lado usa uma porta livre qualquer.
            port: 0,
            limits,
            video: true,
            ..Config::new(identity, peers, settings, Box::new(launcher))
        });
        let engine = Arc::new(engine.expect("motor"));
        let awake = Arc::new(AtomicBool::new(true));
        let (interface, open) = (Arc::downgrade(&engine), Arc::clone(&awake));
        std::thread::spawn(move || {
            while let Some(engine) = interface.upgrade() {
                if open.load(Ordering::Relaxed) {
                    engine.beat();
                }
                drop(engine);
                std::thread::sleep(20 * MS);
            }
        });
        Self {
            engine: Some(engine),
            desk,
            id,
            process,
            awake,
            network,
        }
    }

    fn engine(&self) -> &Engine {
        self.engine.as_ref().expect("motor em funcionamento")
    }

    pub fn ask(&self, command: Command) {
        self.engine().ask(command);
    }

    pub fn view(&self) -> Arc<Snapshot> {
        self.engine().view()
    }

    /// Fecha o programa.
    pub fn close(&mut self) {
        let engine = self.engine.take();
        let gone = Arc::downgrade(engine.as_ref().expect("motor"));
        drop(engine);
        until("o programa fechar", || gone.strong_count() == 0);
    }

    /// Mata o processo de entrada.
    pub fn kill_process(&self) {
        let process = self.process.lock().unwrap_or_else(PoisonError::into_inner);
        process.as_ref().expect("processo").kill();
    }

    /// Espera o retrato mostrar algo.
    pub fn wait(&self, what: &str, test: impl Fn(&Snapshot) -> bool) -> Arc<Snapshot> {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let view = self.view();
            if test(&view) {
                return view;
            }
            assert!(Instant::now() < deadline, "esperando {what}: {view:#?}");
            std::thread::sleep(2 * MS);
        }
    }

    pub fn wait_stage(&self, stage: Stage) -> Arc<Snapshot> {
        self.wait(&format!("{stage:?}"), |v| {
            v.session.as_ref().is_some_and(|s| s.stage == stage)
        })
    }

    /// Espera a sessão acabar e devolve como foi.
    pub fn wait_end(&self) -> Outcome {
        let view = self.wait("fim", |v| v.session.is_none() && v.outcome.is_some());
        view.outcome.clone().expect("resultado")
    }

    /// Começa a receber e devolve o endereço.
    pub fn receive(&self, pairing: bool) -> SocketAddr {
        self.ask(Command::Receive { pairing });
        let view = self.wait("recepção", |v| v.receiving.is_some());
        view.receiving.as_ref().expect("recepção").addresses[0]
    }

    /// Espera os aplicativos receberem isto, e nada além.
    pub fn wait_seen(&self, expected: &[Seen]) {
        let mut seen = Vec::new();
        until(&format!("{expected:?}"), || {
            seen.extend(self.desk.seen());
            assert!(expected.starts_with(&seen), "{seen:?}, e não {expected:?}");
            seen.len() == expected.len()
        });
    }
}

pub fn until(what: &str, mut test: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !test() {
        assert!(Instant::now() < deadline, "esperando {what}");
        std::thread::sleep(2 * MS);
    }
}

pub fn press(key: KeyUsage) -> Seen {
    Seen::Held(Held::Key(key), Phase::Down)
}

pub fn release(key: KeyUsage) -> Seen {
    Seen::Held(Held::Key(key), Phase::Up)
}

/// Computadores já pareados, todos com todos.
pub fn group<const N: usize>(names: [&str; N], limits: Limits) -> [Side; N] {
    let known = names.map(|name| (Identity::ephemeral(), name));
    let ids = known.each_ref().map(|(me, name)| (me.id(), *name));
    known.map(|(me, name)| {
        let others: Vec<_> = ids
            .iter()
            .copied()
            .filter(|(id, _)| *id != me.id())
            .collect();
        Side::with(name, me, &others, limits)
    })
}

/// Dois computadores já pareados.
pub fn paired() -> [Side; 2] {
    group(["Mesa", "Sala"], Limits::default())
}

/// Pede para controlar, e o outro lado vê o pedido.
pub fn ask(a: &Side, b: &Side) {
    let at = Some(b.receive(false));
    a.ask(Command::Connect {
        peer: b.id,
        at,
        video: false,
    });
    b.wait_stage(Stage::Invited);
}

/// Conecta, com a permissão de quem recebe.
pub fn connect(a: &Side, b: &Side) {
    ask(a, b);
    b.ask(Command::Decide(Some(INPUT)));
    b.wait_stage(Stage::Ready);
    a.wait_stage(Stage::Ready);
}

/// Ensaia a tecla de saída.
pub fn rehearse(a: &Side) -> Arc<Snapshot> {
    a.ask(Command::Rehearse);
    a.wait("ensaio", |v| {
        v.session
            .as_ref()
            .is_some_and(|s| s.rehearsal == Some(Rehearsal::Listening))
    });
    a.desk.tap(EXIT);
    a.wait("tecla de saída comprovada", |v| {
        v.session.as_ref().is_some_and(|s| s.proven)
    })
}

/// Ensaia a tecla de saída e começa.
pub fn begin(a: &Side, b: &Side) {
    rehearse(a);
    arm(a, b);
}

/// Começa, com a tecla já comprovada.
pub fn arm(a: &Side, b: &Side) {
    a.ask(Command::Arm(PointerMode::Relative));
    a.wait_stage(Stage::Active);
    b.wait_stage(Stage::Active);
    // Nem a tecla do ensaio chegou aos aplicativos.
    assert_eq!(a.desk.seen(), []);
}

/// Dois computadores pareados, com o primeiro controlando o segundo.
pub fn controlling() -> [Side; 2] {
    let [a, b] = paired();
    connect(&a, &b);
    begin(&a, &b);
    [a, b]
}
