//! Computadores completos dentro de um só: a rede é a de verdade, pelo endereço local, e o teclado, o mouse, os
//! aplicativos e a imagem da tela são simulados.
//!
//! O motor fica com quem ensaia, que decide como a interface dele se comporta.

#![forbid(unsafe_code)]

#[cfg(feature = "window")]
pub mod room;
pub mod studio;
#[cfg(feature = "surface")]
pub mod surface;
#[cfg(feature = "window")]
pub mod window;

use std::io::{self, PipeWriter};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use kkvm_engine::{Config, Launcher, Settings, Spawned};
use kkvm_identity::Identity;
use kkvm_lab::{Desk, Seen};
use kkvm_media::Area;
use kkvm_net::Interface;
use kkvm_pairing::{Peer, TrustStore};
use kkvm_platform::{Held, KeyUsage, Phase};
use kkvm_session::{Limits, PeerId};

use studio::Projector;

/// Tecla de saída padrão, F8.
pub const EXIT: KeyUsage = KeyUsage::keyboard(0x41);
/// A tecla A.
pub const A: KeyUsage = KeyUsage::keyboard(0x04);
/// Shift da esquerda.
pub const SHIFT: KeyUsage = KeyUsage::keyboard(0xE1);

/// Folga para uma máquina ocupada. Os prazos exatos são conferidos em tempo virtual, em outros ensaios.
pub const PATIENCE: Duration = Duration::from_secs(20);

/// Uma parada destas no computador dos testes já pode encerrar uma sessão, porque ninguém recebe notícia de
/// ninguém. Numa máquina só ocupada, uma espera curta passa poucos milissegundos do pedido.
const STALL: Duration = Duration::from_millis(250);

/// Roda um ensaio que depende do tempo de verdade. Se ele falha e o computador dos testes parou no meio, a
/// falha não diz nada sobre o programa, e ele roda de novo. Com a máquina em dia, a primeira falha vale.
pub fn steady(rehearsal: impl Fn()) {
    for attempt in 1.. {
        let over = AtomicBool::new(false);
        let (result, stall) = std::thread::scope(|scope| {
            let watch = scope.spawn(|| {
                let mut longest = Duration::ZERO;
                while !over.load(Ordering::Relaxed) {
                    let before = Instant::now();
                    std::thread::sleep(Duration::from_millis(10));
                    longest = longest.max(before.elapsed());
                }
                longest
            });
            let result = catch_unwind(AssertUnwindSafe(&rehearsal));
            over.store(true, Ordering::Relaxed);
            (result, watch.join().unwrap_or_default())
        });
        match result {
            Ok(()) => return,
            Err(_) if attempt < 3 && stall > STALL => {
                println!("O computador dos testes parou por {stall:?}. De novo.");
            }
            Err(failure) => {
                println!("Maior parada do computador dos testes: {stall:?}.");
                resume_unwind(failure);
            }
        }
    }
}

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// O processo de entrada mais recente de um computador.
#[derive(Clone)]
struct Process {
    desk: Desk,
    output: Arc<Mutex<Option<PipeWriter>>>,
}

impl Process {
    /// Morre sem se despedir.
    fn kill(&self) {
        self.desk.kill();
        lock(&self.output).take();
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
        let (event_in, to_panel) = kkvm_engine::EventPipe::open()?;
        let process = Process {
            desk: self.desk.process(),
            output: Arc::new(Mutex::new(Some(to_panel))),
        };
        let platform = process.desk.platform();
        // No programa instalado, o vigia derruba o processo travado. Aqui também é
        // preciso fechar o canal e invalidar o acesso ao computador simulado.
        let watched = process.clone();
        std::thread::spawn(move || {
            kkvm_agent::serve(platform, order_in, event_out, move || watched.kill())
        });
        let output = Arc::clone(&process.output);
        std::thread::spawn(move || {
            let mut chunk = [0; 4_096];
            while let Ok(n) = io::Read::read(&mut from_agent, &mut chunk)
                && n > 0
            {
                let mut output = lock(&output);
                let Some(output) = output.as_mut() else {
                    return;
                };
                if io::Write::write_all(output, &chunk[..n]).is_err() {
                    return;
                }
            }
            lock(&output).take();
        });
        *lock(&self.current) = Some(process.clone());
        Ok(Spawned {
            orders: Box::new(order_out),
            events: event_in,
            kill: Box::new(move || process.kill()),
        })
    }
}

/// Um computador simulado.
pub struct Computer {
    /// Teclado, mouse e aplicativos.
    pub desk: Desk,
    /// O que ele mostra da própria tela e abre da tela dos outros.
    pub projector: Projector,
    /// Chave desta instalação.
    pub id: PeerId,
    /// Se a rede escolhida existe.
    pub network: Arc<AtomicBool>,
    process: Arc<Mutex<Option<Process>>>,
}

impl Computer {
    /// Um computador que não conhece nenhum outro, com a configuração do motor dele.
    pub fn new(name: &str) -> (Self, Config) {
        Self::with(name, Identity::ephemeral(), &[], Limits::default())
    }

    /// Simula um cofre disponível sem ler ou gravar as credenciais da máquina.
    pub fn with_vault(name: &str, vault: &kkvm_identity::MemoryVault) -> (Self, Config) {
        let me = Identity::load_or_create(vault).expect("cofre da bancada");
        Self::with(name, me, &[], Limits::default())
    }

    fn with(
        name: &str,
        identity: Identity,
        known: &[(PeerId, &str)],
        limits: Limits,
    ) -> (Self, Config) {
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
        let computer = Self {
            desk: Desk::new(),
            projector: Projector::default(),
            id,
            network: Arc::new(AtomicBool::new(true)),
            process: Arc::default(),
        };
        let launcher = Threads {
            desk: computer.desk.clone(),
            current: Arc::clone(&computer.process),
        };
        let connected = Arc::clone(&computer.network);
        let cards = Arc::clone(&connected);
        let config = Config {
            cards: Arc::new(move || match cards.load(Ordering::Relaxed) {
                true => vec![Interface::loopback()],
                false => Vec::new(),
            }),
            networks: Arc::new(move || match connected.load(Ordering::Relaxed) {
                true => vec![Interface::loopback()],
                false => Vec::new(),
            }),
            // Cada computador usa uma porta livre qualquer.
            port: 0,
            limits,
            studio: Some(Arc::new(computer.projector.clone())),
            ..Config::new(identity, peers, settings, Box::new(launcher))
        };
        (computer, config)
    }

    /// A pessoa escolhe mostrar este monitor, que o seletor do sistema oferece.
    pub fn show(&self, monitor: u8) {
        let at = self.desk.monitor(monitor).expect("monitor");
        self.projector.choose(Some(Area {
            x: at.x,
            y: at.y,
            width: at.width,
            height: at.height,
        }));
    }

    /// Mata o processo de entrada.
    pub fn kill_process(&self) {
        lock(&self.process).as_ref().expect("processo").kill();
    }
}

/// Computadores já pareados, todos com todos.
pub fn group<const N: usize>(names: [&str; N], limits: Limits) -> [(Computer, Config); N] {
    let known = names.map(|name| (Identity::ephemeral(), name));
    let ids = known.each_ref().map(|(me, name)| (me.id(), *name));
    known.map(|(me, name)| {
        let others: Vec<_> = ids
            .iter()
            .copied()
            .filter(|(id, _)| *id != me.id())
            .collect();
        Computer::with(name, me, &others, limits)
    })
}

/// Espera algo acontecer.
pub fn until(what: &str, mut test: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !test() {
        assert!(Instant::now() < deadline, "esperando {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Uma tecla que desceu nos aplicativos.
pub fn press(key: KeyUsage) -> Seen {
    Seen::Held(Held::Key(key), Phase::Down)
}

/// Uma tecla que subiu nos aplicativos.
pub fn release(key: KeyUsage) -> Seen {
    Seen::Held(Held::Key(key), Phase::Up)
}
