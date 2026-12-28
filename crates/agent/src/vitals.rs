use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use kkvm_guard::{ExitCause, Gate, Source, Supervisor};
use kkvm_ipc::Beat;

use crate::line::{Inbox, Input};

/// O que está em jogo agora.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub(crate) enum Stakes {
    /// Nenhum dispositivo aberto.
    None = 0,
    /// Limpando: só este processo precisa andar.
    Main = 1,
    /// Entrada em curso: o painel inteiro precisa andar.
    All = 2,
}

/// Sinais de progresso, lidos por uma thread que não faz mais nada.
#[derive(Default)]
pub(crate) struct Vitals {
    interface: AtomicU32,
    network: AtomicU32,
    main: AtomicU32,
    stakes: AtomicU8,
}

impl Vitals {
    /// O painel deu sinal de vida.
    pub fn panel(&self, beat: Beat) {
        self.interface.store(beat.interface, Ordering::Relaxed);
        self.network.store(beat.network, Ordering::Relaxed);
    }

    /// A thread principal deu uma volta.
    pub fn main(&self, stakes: Stakes) {
        self.stakes.store(stakes as u8, Ordering::Relaxed);
        self.main.fetch_add(1, Ordering::Relaxed);
    }
}

/// Depois de 500 ms sem progresso, ainda é preciso detectar a parada, derrubar o auxiliar
/// e iniciar outro para soltar a entrada antes dos 750 ms. Reservar 150 ms para estes passos.
const GRACE: Duration = Duration::from_millis(100);

/// Vigia enquanto a sessão existir. Painel parado devolve o uso local. Thread principal parada, depois de
/// `limit` e uma folga, chama `abort`: o sistema desfaz a captura quando o processo termina.
pub(crate) fn watch(
    vitals: &Arc<Vitals>,
    gate: Arc<Gate>,
    inbox: Inbox,
    limit: Duration,
    abort: impl Fn() + Send + 'static,
) {
    let vitals = Arc::downgrade(vitals);
    std::thread::spawn(move || run(&vitals, &gate, &inbox, limit, abort));
}

fn run(vitals: &Weak<Vitals>, gate: &Gate, inbox: &Inbox, limit: Duration, abort: impl Fn()) {
    let born = Instant::now();
    let mut supervisor = Supervisor::new(limit);
    let mut stakes = Stakes::None as u8;
    let mut hung: Option<Duration> = None;
    loop {
        std::thread::sleep(limit / 20);
        let Some(vitals) = vitals.upgrade() else {
            return;
        };
        let now = born.elapsed();
        let current = vitals.stakes.load(Ordering::Relaxed);
        if current != stakes {
            stakes = current;
            hung = None;
            for (source, needs) in [
                (Source::Interface, Stakes::All),
                (Source::Network, Stakes::All),
                (Source::Agent, Stakes::Main),
            ] {
                if stakes >= needs as u8 {
                    supervisor.watch(source, now);
                } else {
                    supervisor.unwatch(source);
                }
            }
        }
        for (source, counter) in [
            (Source::Interface, &vitals.interface),
            (Source::Network, &vitals.network),
            (Source::Agent, &vitals.main),
        ] {
            supervisor.progress(source, counter.load(Ordering::Relaxed), now);
        }
        match supervisor.stalled(now) {
            Some(Source::Agent) => {
                gate.disengage(ExitCause::Supervision);
                if now >= *hung.get_or_insert(now) + GRACE {
                    abort();
                    return;
                }
            }
            Some(panel) => {
                gate.disengage(ExitCause::Supervision);
                inbox.try_put(Input::Stalled);
                // Avisado uma vez. A thread principal continua vigiada.
                supervisor.unwatch(panel);
            }
            None => hung = None,
        }
    }
}
