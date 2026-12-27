//! Da conexão até a janela de quem assiste.

use std::collections::VecDeque;
use std::future::{Future, poll_fn};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use crate::{Coded, Picture};

/// Quadros à espera do decodificador. Com mais do que isto ele está ficando para trás, e pular para um
/// quadro novo é melhor do que mostrar o passado.
const WAITING: usize = 3;

/// Entre um pedido de quadro decodificável sozinho e o próximo.
const ASK_EVERY: Duration = Duration::from_millis(250);

/// O que o motor precisa saber de quem decodifica.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Watched {
    /// Falta um quadro que se decodifique sozinho. Peça a quem mostra.
    NeedKey,
    /// O decodificador parou de funcionar. Nada vem depois.
    Failed,
}

/// A imagem que está na janela.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    /// Quando ficou pronta.
    pub at: Instant,
    /// Largura e altura, em pixels.
    pub size: (u32, u32),
    /// Mostra o monitor como ele ficou no último [`Watching::moved`].
    pub current: bool,
}

/// Se um quadro é posterior a outro. O tempo deles dá a volta em 32 bits, em treze horas.
const fn is_after(time: u32, other: u32) -> bool {
    time.wrapping_sub(other).cast_signed() > 0
}

/// Lado do motor de uma imagem recebida. Descartar encerra, apaga a última imagem e recusa as próximas.
pub struct Watching(Arc<Desk>);

/// Lado do decodificador. Se ele some antes do fim, a imagem falhou.
pub struct Reel(Arc<Desk>);

/// Lado da janela: a imagem mais nova, e só ela.
#[derive(Clone)]
pub struct Screen(Arc<Desk>);

struct Desk {
    state: Mutex<State>,
    /// Avisa o decodificador.
    frames: Condvar,
    /// Avisa a janela.
    notify: Box<dyn Fn() + Send + Sync>,
}

struct State {
    over: bool,
    /// Quadros por decodificar, cada um com o tempo dele.
    queue: VecDeque<(Coded, u32)>,
    /// Tempo do último quadro que o decodificador levou.
    taken: u32,
    /// Falta um quadro anterior: só serve um que se decodifique sozinho.
    broken: bool,
    /// Último pedido, enquanto ele não é atendido.
    asked: Option<Instant>,
    news: Option<Watched>,
    waker: Option<Waker>,
    /// Último quadro com o monitor como era, enquanto não aparece a imagem de um posterior. Depois dela a
    /// comparação não se repete: com a volta do tempo, ela só vale por algumas horas.
    old: Option<u32>,
    shown: u64,
    latest: Option<Latest>,
}

struct Latest {
    picture: Picture,
    at: Instant,
    /// Tempo do quadro de onde veio.
    time: u32,
}

impl State {
    /// Descarta o que não dá mais para decodificar.
    fn skip(&mut self, now: Instant) {
        self.queue.clear();
        self.broken = true;
        let again = |at| now.saturating_duration_since(at) >= ASK_EVERY;
        if self.asked.is_none_or(again) {
            self.asked = Some(now);
            self.news = Some(Watched::NeedKey);
        }
    }

    fn finish(&mut self) {
        self.over = true;
        self.queue.clear();
        self.latest = None;
    }
}

impl Desk {
    fn lock(&self) -> MutexGuard<'_, State> {
        // Uma falha na thread do decodificador não derruba o motor nem a janela.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Muda o estado e avisa o decodificador e, se há novidade, o motor.
    fn change<R>(&self, change: impl FnOnce(&mut State) -> R) -> R {
        let mut state = self.lock();
        let result = change(&mut state);
        let waker = state.news.and_then(|_| state.waker.take());
        drop(state);
        self.frames.notify_all();
        if let Some(waker) = waker {
            waker.wake();
        }
        result
    }
}

impl Watching {
    /// Uma imagem que ainda não chegou. `notify` é chamado em qualquer thread quando há o que desenhar ou
    /// apagar.
    pub fn new(notify: impl Fn() + Send + Sync + 'static) -> (Self, Reel) {
        let desk = Arc::new(Desk {
            state: Mutex::new(State {
                over: false,
                queue: VecDeque::with_capacity(WAITING),
                taken: 0,
                broken: true,
                asked: None,
                news: None,
                waker: None,
                old: None,
                shown: 0,
                latest: None,
            }),
            frames: Condvar::new(),
            notify: Box::new(notify),
        });
        (Self(desk.clone()), Reel(desk))
    }

    /// Para a janela.
    pub fn screen(&self) -> Screen {
        Screen(self.0.clone())
    }

    /// Entrega um quadro e o tempo dele, que cresce a cada um. `contiguous` diz se nenhum se perdeu entre o
    /// anterior e este.
    pub fn push(&self, frame: Coded, time: u32, contiguous: bool) {
        self.0.change(|state| {
            if state.over {
                return;
            }
            if frame.key {
                // Os que esperavam já não importam: este começa de novo.
                state.queue.clear();
                (state.broken, state.asked, state.news) = (false, None, None);
            } else if state.broken || !contiguous || state.queue.len() == WAITING {
                return state.skip(frame.at);
            }
            state.queue.push_back((frame, time));
        });
    }

    /// O monitor mudou de lugar ou de tamanho, e o último quadro com ele como era tem este tempo. Até aparecer
    /// uma imagem posterior, [`Shown::current`] diz que a da janela é a antiga.
    pub fn moved(&self, last: u32) {
        self.0.change(|state| {
            let new = state
                .latest
                .as_ref()
                .is_some_and(|l| is_after(l.time, last));
            state.old = (!new).then_some(last);
        });
    }

    /// A imagem mais nova.
    pub fn last(&self) -> Option<Shown> {
        let state = self.0.lock();
        state.latest.as_ref().map(|latest| Shown {
            at: latest.at,
            size: (latest.picture.width, latest.picture.height),
            current: state.old.is_none(),
        })
    }

    /// Próxima novidade do decodificador. Pode ser cancelada sem perder nada.
    pub fn next(&self) -> impl Future<Output = Watched> + '_ {
        poll_fn(|cx| self.poll(cx))
    }

    fn poll(&self, cx: &mut Context<'_>) -> Poll<Watched> {
        let mut state = self.0.lock();
        if let Some(news) = state.news.take() {
            return Poll::Ready(news);
        }
        state.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

impl Drop for Watching {
    fn drop(&mut self) {
        self.0.change(State::finish);
        (self.0.notify)();
    }
}

impl Reel {
    /// Espera o próximo quadro. Devolve `None` quando a imagem acabou.
    pub fn next(&self) -> Option<Coded> {
        let mut state = self.0.lock();
        loop {
            if state.over {
                return None;
            }
            if let Some((frame, time)) = state.queue.pop_front() {
                state.taken = time;
                return Some(frame);
            }
            state = self
                .0
                .frames
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// O decodificador não entendeu o último quadro.
    pub fn reject(&self) {
        self.0.change(|state| state.skip(Instant::now()));
    }

    /// Mostra uma imagem no lugar da anterior. Depois do fim, ela é descartada.
    ///
    /// Ela tem de ser a do último quadro que [`Self::next`] devolveu: é por ele que se sabe se um clique nela
    /// ainda vale. Um decodificador que segurasse uma imagem até o quadro seguinte também atrasaria todas.
    pub fn show(&self, picture: Picture) {
        let at = Instant::now();
        // A anterior é liberada fora da trava, para não atrasar a janela.
        let replaced = self.0.change(|state| {
            let time = state.taken;
            (!state.over).then(|| {
                state.shown += 1;
                state.old = state.old.filter(|old| !is_after(time, *old));
                let new = Latest { picture, at, time };
                std::mem::replace(&mut state.latest, Some(new))
            })
        });
        if replaced.is_some() {
            (self.0.notify)();
        }
    }
}

impl Drop for Reel {
    fn drop(&mut self) {
        let failed = self.0.change(|state| {
            let failed = !state.over;
            if failed {
                state.finish();
                state.news = Some(Watched::Failed);
            }
            failed
        });
        if failed {
            (self.0.notify)();
        }
    }
}

impl Screen {
    /// A imagem mais nova e o número dela, que muda a cada imagem. `None` quando não há o que mostrar: apague
    /// o que estava desenhado.
    pub fn latest(&self) -> Option<(u64, Picture)> {
        let state = self.0.lock();
        let latest = state.latest.as_ref()?;
        Some((state.shown, latest.picture.clone()))
    }
}

/// Duas são iguais quando mostram a mesma imagem ao vivo.
impl PartialEq for Screen {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Screen {}

impl std::fmt::Debug for Screen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Screen")
    }
}
