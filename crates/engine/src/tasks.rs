use std::future::Future;
use std::time::{Duration, Instant, SystemTime};

use kkvm_identity::Moment;
use tokio::task::JoinHandle;

/// Relógio do motor. Prazos usam o monotônico; o de parede só reconhece mensagens antigas.
#[derive(Clone, Copy)]
pub(crate) struct Clock(Instant);

impl Clock {
    pub fn start() -> Self {
        Self(Instant::now())
    }

    pub fn now(self) -> Moment {
        let unix = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default();
        Moment {
            mono: self.mono(),
            unix: unix.as_secs(),
        }
    }

    pub fn mono(self) -> Duration {
        self.0.elapsed()
    }

    /// O mesmo instante, no relógio do sistema.
    pub fn at(self, mono: Duration) -> Instant {
        self.0 + mono
    }
}

/// Trabalho que termina quando deixa de interessar a alguém.
pub(crate) struct Task(JoinHandle<()>);

impl Task {
    pub fn spawn(work: impl Future<Output = ()> + 'static) -> Self {
        Self(tokio::task::spawn_local(work))
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        self.0.abort();
    }
}
