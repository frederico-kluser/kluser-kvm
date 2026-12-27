//! Um motor em cada computador simulado, com uma interface que só o mantém vivo.

use std::net::SocketAddr;
use std::ops::Deref;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use kkvm_engine::{Command, Config, Engine, ImageStage, Outcome, Snapshot, Stage};
use kkvm_ipc::Rehearsal;
use kkvm_lab::Seen;
use kkvm_session::{Grants, Limits};
use kkvm_wire::PointerMode;
pub use kkvm_workbench::{A, EXIT, SHIFT, press, release, steady, until};
use kkvm_workbench::{Computer, PATIENCE};

pub const INPUT: Grants = Grants {
    input: true,
    video: false,
};
pub const BOTH: Grants = Grants {
    input: true,
    video: true,
};

const MS: Duration = Duration::from_millis(1);

/// Um computador com o motor em funcionamento.
pub struct Side {
    engine: Option<Arc<Engine>>,
    computer: Computer,
    /// Enquanto for falso, a interface está travada.
    pub awake: Arc<AtomicBool>,
}

impl Deref for Side {
    type Target = Computer;

    fn deref(&self) -> &Computer {
        &self.computer
    }
}

impl From<(Computer, Config)> for Side {
    fn from((computer, config): (Computer, Config)) -> Self {
        let engine = Arc::new(Engine::start(config).expect("motor"));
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
            computer,
            awake,
        }
    }
}

impl Side {
    pub fn new(name: &str) -> Self {
        Computer::new(name).into()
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

    pub fn wait_image(&self, stage: ImageStage) -> Arc<Snapshot> {
        self.wait(&format!("imagem {stage:?}"), |v| {
            v.session.as_ref().is_some_and(|s| s.image.stage == stage)
        })
    }

    /// Espera a sessão acabar e devolve como foi.
    pub fn wait_end(&self) -> Outcome {
        let view = self.wait("fim", |v| v.session.is_none() && v.outcome.is_some());
        let outcome = view.outcome.clone().expect("resultado");
        // Só aparece se o ensaio falhar.
        println!("fim em {}: {outcome:?}", view.me.nickname);
        outcome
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

/// Computadores já pareados, todos com todos.
pub fn group<const N: usize>(names: [&str; N], limits: Limits) -> [Side; N] {
    kkvm_workbench::group(names, limits).map(Side::from)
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

/// Pede para controlar com a imagem da tela, e o outro lado vê o pedido.
pub fn ask_with_image(a: &Side, b: &Side) {
    // O sistema leva um instante para dizer o que comprime e o que abre.
    a.wait("formatos", |v| v.can_watch);
    b.wait("formatos", |v| v.can_show);
    let at = Some(b.receive(false));
    a.ask(Command::Connect {
        peer: b.id,
        at,
        video: true,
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
