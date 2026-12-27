use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::Semaphore;

use super::{Credential, Pending, RelayFailure, RelayProvider};

/// Como o provedor falso se comporta.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Emite.
    #[default]
    Works,
    /// Recusa a chave de serviço.
    BadKey,
    /// Falha.
    Down,
    /// Não responde até [`FakeRelay::release`].
    Hangs,
}

/// Provedor falso, para ensaios. Não fala com ninguém e guarda o que lhe pediram.
#[derive(Clone, Debug)]
pub struct FakeRelay(Arc<Shared>);

#[derive(Debug)]
struct Shared {
    state: Mutex<State>,
    gate: Semaphore,
}

#[derive(Debug, Default)]
struct State {
    mode: Mode,
    issued: Vec<Duration>,
    revoked: Vec<String>,
}

impl Default for FakeRelay {
    fn default() -> Self {
        Self(Arc::new(Shared {
            state: Mutex::default(),
            gate: Semaphore::new(0),
        }))
    }
}

impl FakeRelay {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Muda o comportamento dos próximos pedidos.
    pub fn set(&self, mode: Mode) {
        self.state().mode = mode;
    }

    /// Deixa um pedido parado em [`Mode::Hangs`] terminar com sucesso.
    pub fn release(&self) {
        self.0.gate.add_permits(1);
    }

    /// Validades pedidas, em ordem.
    pub fn issued(&self) -> Vec<Duration> {
        self.state().issued.clone()
    }

    /// Usuários revogados, em ordem.
    pub fn revoked(&self) -> Vec<String> {
        self.state().revoked.clone()
    }
}

impl RelayProvider for FakeRelay {
    fn issue(&self, lifetime: Duration) -> Pending<Result<Credential, RelayFailure>> {
        let mut state = self.state();
        state.issued.push(lifetime);
        let (mode, number) = (state.mode, state.issued.len());
        drop(state);
        let shared = self.0.clone();
        Box::pin(async move {
            match mode {
                Mode::Works => {}
                Mode::BadKey => return Err(RelayFailure::Key),
                Mode::Down => return Err(RelayFailure::Unavailable),
                Mode::Hangs => match shared.gate.acquire().await {
                    Ok(permit) => permit.forget(),
                    Err(_) => return Err(RelayFailure::Unavailable),
                },
            }
            Ok(Credential {
                urls: vec!["turn:relay.example.com:3478?transport=udp".into()],
                username: format!("usuario-{number}"),
                password: format!("senha-{number}"),
            })
        })
    }

    fn revoke(&self, username: &str) -> Pending<Result<(), RelayFailure>> {
        self.state().revoked.push(username.to_owned());
        Box::pin(async { Ok(()) })
    }
}
