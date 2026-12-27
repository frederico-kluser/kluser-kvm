//! Uma vaga só: quem chega toma o lugar de quem esperava.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Entre a captura, que segue o ritmo da tela, e o codificador, que só olha quando tem a vez.
pub(crate) struct Slot<T> {
    state: Mutex<State<T>>,
    news: Condvar,
}

struct State<T> {
    waiting: Option<T>,
    over: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Taken<T> {
    New(T),
    /// Nada chegou no prazo.
    Nothing,
    /// Nada mais vai chegar.
    Over,
}

impl<T> Slot<T> {
    pub(crate) fn new() -> Self {
        let state = State {
            waiting: None,
            over: false,
        };
        Self {
            state: Mutex::new(state),
            news: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn put(&self, value: T) {
        let mut state = self.lock();
        // O que sai é liberado depois da trava: devolver uma imagem ao sistema pode demorar.
        let _left = if state.over {
            Some(value)
        } else {
            state.waiting.replace(value)
        };
        drop(state);
        self.news.notify_all();
    }

    /// Espera por até `patience`.
    pub(crate) fn take(&self, patience: Duration) -> Taken<T> {
        let limit = Instant::now() + patience;
        let mut state = self.lock();
        loop {
            if state.over {
                return Taken::Over;
            }
            if let Some(value) = state.waiting.take() {
                return Taken::New(value);
            }
            let left = limit.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Taken::Nothing;
            }
            let waited = self.news.wait_timeout(state, left);
            state = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.lock().waiting.is_none()
    }

    /// Esvazia a vaga e recusa o que ainda chegar.
    pub(crate) fn close(&self) {
        let mut state = self.lock();
        state.over = true;
        let _left = state.waiting.take();
        drop(state);
        self.news.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    /// Mais do que qualquer ensaio espera.
    const LONG: Duration = Duration::from_secs(60);

    #[test]
    fn so_o_mais_novo_espera_e_sai_uma_vez() {
        let slot = Slot::new();
        for value in 1..=100 {
            slot.put(value);
        }
        assert_eq!(slot.take(LONG), Taken::New(100));
        assert_eq!(slot.take(Duration::ZERO), Taken::Nothing);
    }

    #[test]
    fn o_que_perde_a_vaga_e_liberado_na_hora() {
        let slot = Slot::new();
        let (first, second) = (Arc::new(1), Arc::new(2));
        let held = || (Arc::strong_count(&first), Arc::strong_count(&second));
        slot.put(first.clone());
        slot.put(second.clone());
        assert_eq!(held(), (1, 2));
        slot.close();
        assert_eq!(held(), (1, 1));
        slot.put(first.clone());
        assert_eq!(held(), (1, 1));
    }

    #[test]
    fn espera_o_prazo_e_nao_mais() {
        let slot = Slot::<u8>::new();
        let (start, patience) = (Instant::now(), Duration::from_millis(30));
        assert_eq!(slot.take(patience), Taken::Nothing);
        assert!(start.elapsed() >= patience);
    }

    #[test]
    fn chegar_e_fechar_acordam_quem_espera() {
        let slot = Arc::new(Slot::new());
        let other = slot.clone();
        let taker = thread::spawn(move || [other.take(LONG), other.take(LONG)]);
        slot.put(7);
        while !slot.is_empty() {
            thread::yield_now();
        }
        slot.close();
        let taken = taker.join().expect("sem pânico");
        assert_eq!(taken, [Taken::New(7), Taken::Over]);
    }
}
