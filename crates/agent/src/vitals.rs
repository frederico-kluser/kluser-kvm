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

/// Depois que o vigia detecta a parada, o auxiliar tem uma última oportunidade
/// de sair. O substituto ainda precisa soltar a entrada antes dos 750 ms.
const GRACE: Duration = Duration::from_millis(100);

/// Vigia enquanto a sessão existir. Painel parado devolve o uso local. Se a
/// thread principal continuar parada além da tolerância, `abort` deixa o
/// sistema desfazer a captura ao terminar o processo.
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

fn sampled(limit: Duration, period: Duration) -> Supervisor {
    // O vigia pode demorar um ciclo para ver a última mudança e outro
    // para perceber o vencimento. O contador da interface ainda passa
    // pela leitura periódica do motor antes de chegar ao agente.
    let local = limit.saturating_sub(2 * period);
    Supervisor::new(local).with_limit(Source::Interface, local.saturating_sub(Beat::PERIOD))
}

fn run(vitals: &Weak<Vitals>, gate: &Gate, inbox: &Inbox, limit: Duration, abort: impl Fn()) {
    let born = Instant::now();
    let period = limit / 20;
    let mut supervisor = sampled(limit, period);
    let mut stakes = Stakes::None as u8;
    let mut hung: Option<Duration> = None;
    loop {
        std::thread::sleep(period);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prazo_conta_desde_o_ultimo_progresso_inclusive_a_amostragem() {
        let limit = Supervisor::LIMIT;
        let period = limit / 20;
        let last = limit * 2;
        for (source, delay) in [
            (Source::Interface, Beat::PERIOD),
            (Source::Network, Duration::ZERO),
            (Source::Agent, Duration::ZERO),
        ] {
            let mut supervisor = sampled(limit, period);
            supervisor.watch(source, last - Beat::PERIOD);
            // A última mudança ocorre logo depois da coleta. O motor só a
            // repassa na leitura seguinte e o vigia pode gastar mais um ciclo.
            let seen = last + delay + period;
            supervisor.progress(source, 1, seen);
            assert_eq!(supervisor.stalled(seen + Beat::PERIOD * 2), None);
            // Um contador repetido não renova. Reserve outro ciclo para
            // observar o vencimento antes de esgotar o prazo da pessoa.
            let check = last + limit - period;
            assert_eq!(supervisor.stalled(check - period), None, "{source:?}");
            supervisor.progress(source, 1, check);
            assert_eq!(supervisor.stalled(check), Some(source), "{source:?}");
        }
    }
}
