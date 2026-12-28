//! De quem mostra a tela até a conexão.

use std::collections::VecDeque;
use std::future::{Future, poll_fn};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use kkvm_wire::Area;

use crate::{Coded, Quality};

/// Sem nada novo na tela, a última imagem é comprimida de novo neste intervalo. Assim quem assiste distingue
/// uma tela parada de uma conexão parada, e a imagem que saiu com pressa vai ficando nítida.
pub const STILL: Duration = Duration::from_millis(250);

/// Quadros entre a captura e a conexão ao mesmo tempo: um no codificador, outro à espera da rede.
const TURNS: usize = 2;

/// Por que não há mais imagem.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum End {
    /// A pessoa fechou o seletor, ou parou pelo sistema.
    Cancelled,
    /// O sistema não permite capturar a tela.
    Denied,
    /// Não há monitor para mostrar.
    NoMonitor,
    /// O que era mostrado deixou de existir. Mostrar outra coisa exige outra escolha.
    SourceGone,
    /// Este computador não tem como capturar ou comprimir a tela.
    Unsupported,
    /// A captura ou o codificador falhou.
    Failed,
}

impl End {
    /// Se foi uma escolha, e não um problema.
    pub const fn is_choice(self) -> bool {
        matches!(self, Self::Cancelled)
    }

    /// Explicação curta para a interface.
    pub const fn describe(self) -> &'static str {
        match self {
            Self::Cancelled => "A tela não está sendo mostrada.",
            Self::Denied => "O sistema não permitiu mostrar a tela.",
            Self::NoMonitor => "Este computador não tem monitor para mostrar.",
            Self::SourceGone => "O monitor que era mostrado foi desligado ou retirado.",
            Self::Unsupported => "Este computador não consegue mostrar a tela.",
            Self::Failed => "A captura da tela falhou.",
        }
    }
}

/// O que aconteceu com um compartilhamento.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shared {
    /// A pessoa escolheu o monitor, ou ele mudou de lugar ou de tamanho. O lugar é `None` se o sistema não o
    /// informa. Nenhum quadro vem depois disto antes de [`Sharing::begin`].
    Chosen(Option<Area>),
    /// Um quadro para enviar, na ordem.
    Frame(Coded),
    /// Acabou. Nada vem depois.
    Ended(End),
}

/// Lado do motor de um compartilhamento. Descartar encerra: nenhum quadro sai depois.
pub struct Sharing(Arc<Desk>);

/// Lado da captura de um compartilhamento. Se todas as cópias somem sem [`Self::end`], ele falhou.
#[derive(Clone)]
pub struct Outlet(Arc<Adapter>);

/// A vez de comprimir um quadro. Descartar sem entregar devolve a vez.
pub struct Turn {
    desk: Arc<Desk>,
    /// Este quadro precisa ser decodificável sozinho.
    pub key: bool,
    /// Vale a partir deste quadro.
    pub quality: Quality,
    round: u32,
    given: bool,
}

struct Adapter(Arc<Desk>);

struct Desk {
    state: Mutex<State>,
    /// Avisa quem espera a vez.
    turns: Condvar,
}

struct State {
    /// Quem assiste está pronto, e sabe onde o monitor está.
    live: bool,
    /// Nenhum quadro cabe na rede por enquanto.
    paused: bool,
    over: bool,
    quality: Quality,
    key: bool,
    /// Vezes dadas cujo quadro ainda não foi para a conexão.
    out: usize,
    /// Quando o próximo quadro seria esperado, na cadência pedida.
    due: Option<Instant>,
    ready: VecDeque<Coded>,
    /// Lugar do monitor, depois da escolha.
    area: Option<Option<Area>>,
    /// O motor ainda não soube do último.
    moved: bool,
    /// Muda quando os quadros que ainda não saíram deixam de servir.
    round: u32,
    end: Option<End>,
    waker: Option<Waker>,
}

impl State {
    /// Descarta o que ainda não saiu, inclusive o quadro de uma vez já dada. O próximo se decodifica sozinho.
    fn restart(&mut self) {
        self.round = self.round.wrapping_add(1);
        self.out -= self.ready.len();
        self.ready.clear();
        self.key = true;
    }
}

impl Desk {
    fn lock(&self) -> MutexGuard<'_, State> {
        // Uma falha na thread de captura não derruba o motor.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Muda o estado e avisa os dois lados.
    fn change<R>(&self, change: impl FnOnce(&mut State) -> R) -> R {
        let mut state = self.lock();
        let result = change(&mut state);
        let waker = state.waker.take();
        drop(state);
        self.turns.notify_all();
        if let Some(waker) = waker {
            waker.wake();
        }
        result
    }
}

impl Sharing {
    /// Um compartilhamento que ainda não mostra nada.
    pub fn new() -> (Self, Outlet) {
        let desk = Arc::new(Desk {
            state: Mutex::new(State {
                live: false,
                paused: false,
                over: false,
                quality: Quality::FULL,
                key: true,
                out: 0,
                due: None,
                ready: VecDeque::with_capacity(TURNS),
                area: None,
                moved: false,
                round: 0,
                end: None,
                waker: None,
            }),
            turns: Condvar::new(),
        });
        (Self(desk.clone()), Outlet(Arc::new(Adapter(desk))))
    }

    /// Quem assiste sabe onde o monitor está: libera os quadros, a partir de um que se decodifica sozinho.
    /// Não faz nada se ele acaba de mudar outra vez, porque [`Shared::Chosen`] ainda vai dizer isso.
    pub fn begin(&self) {
        self.0.change(|state| state.live = !state.moved);
    }

    /// Muda a qualidade dos próximos quadros. Depois de uma pausa, eles voltam.
    pub fn tune(&self, quality: Quality) {
        self.0
            .change(|state| (state.quality, state.paused) = (quality, false));
    }

    /// Nenhum quadro sai até [`Self::tune`]. Os que ainda não saíram são descartados: na volta, só a tela de
    /// então interessa.
    pub fn pause(&self) {
        self.0.change(|state| {
            state.paused = true;
            state.restart();
        });
    }

    /// Pede que o próximo quadro se decodifique sozinho.
    pub fn refresh(&self) {
        self.0.change(|state| state.key = true);
    }

    /// Próximo acontecimento. Os quadros só vêm com `room`, quando a conexão pode levar mais um. Pode ser
    /// cancelada sem perder nada.
    pub fn next(&self, room: bool) -> impl Future<Output = Shared> + '_ {
        poll_fn(move |cx| self.poll(cx, room))
    }

    fn poll(&self, cx: &mut Context<'_>, room: bool) -> Poll<Shared> {
        let mut state = self.0.lock();
        if let Some(area) = state.area.filter(|_| state.moved) {
            state.moved = false;
            return Poll::Ready(Shared::Chosen(area));
        }
        if let Some(why) = state.end.take() {
            return Poll::Ready(Shared::Ended(why));
        }
        if room && let Some(frame) = state.ready.pop_front() {
            state.out -= 1;
            drop(state);
            self.0.turns.notify_all();
            return Poll::Ready(Shared::Frame(frame));
        }
        state.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

impl Drop for Sharing {
    fn drop(&mut self) {
        self.0.change(|state| {
            state.over = true;
            state.ready.clear();
        });
    }
}

impl Outlet {
    /// A pessoa escolheu este monitor, ou ele mudou de lugar ou de tamanho. O lugar usa as unidades do ponteiro
    /// deste computador, as mesmas de [`kkvm_wire::Monitor`]. Repetir o mesmo lugar não faz nada.
    ///
    /// Chame antes de pedir a vez do primeiro quadro do lugar novo. Os do anterior que ainda não saíram são
    /// descartados, inclusive o de uma vez já dada, e o próximo só sai quando quem assiste souber do lugar.
    /// Assim ninguém clica em uma imagem que já não corresponde ao monitor.
    pub fn chosen(&self, area: Option<Area>) {
        self.0.0.change(|state| {
            if state.area == Some(area) {
                return;
            }
            state.area = Some(area);
            (state.moved, state.live) = (true, false);
            state.restart();
        });
    }

    /// Espera a vez de comprimir um quadro. Devolve `None` quando o compartilhamento acabou.
    ///
    /// Peça a vez antes de olhar a tela, e comprima a imagem mais nova que houver. Sem imagem nova em
    /// [`STILL`], comprima a última outra vez.
    pub fn turn(&self) -> Option<Turn> {
        let desk = &self.0.0;
        let mut state = desk.lock();
        loop {
            if state.over {
                return None;
            }
            let wait = |state| {
                desk.turns
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner)
            };
            if !state.live || state.paused || state.out == TURNS {
                state = wait(state);
                continue;
            }
            let now = Instant::now();
            let interval = state.quality.interval();
            // Um quadro pode se adiantar um intervalo. Sem essa folga, uma tela no mesmo ritmo do limite
            // esperaria a cada quadro.
            let due = state.due.map_or(now, |due| due.max(now));
            let early = (due - now).saturating_sub(interval);
            if early > Duration::ZERO {
                let (next, _) = desk
                    .turns
                    .wait_timeout(state, early)
                    .unwrap_or_else(PoisonError::into_inner);
                state = next;
                continue;
            }
            state.due = Some(due + interval);
            state.out += 1;
            return Some(Turn {
                desk: desk.clone(),
                key: std::mem::take(&mut state.key),
                quality: state.quality,
                round: state.round,
                given: false,
            });
        }
    }

    /// Encerra pela captura. Só o primeiro motivo vale.
    pub fn end(&self, why: End) {
        self.0.end(why);
    }
}

impl Adapter {
    fn end(&self, why: End) {
        self.0.change(|state| {
            if !state.over {
                state.over = true;
                state.ready.clear();
                state.end = Some(why);
            }
        });
    }
}

impl Drop for Adapter {
    fn drop(&mut self) {
        self.end(End::Failed);
    }
}

impl Turn {
    /// Entrega o quadro comprimido. Os quadros saem na ordem em que são entregues.
    pub fn give(mut self, frame: Coded) {
        self.given = true;
        self.desk.clone().change(|state| {
            // O codificador não atendeu ao pedido: a próxima vez o repete.
            state.key |= self.key && !frame.key;
            if self.round != state.round {
                state.out -= 1;
            } else if !state.over {
                state.ready.push_back(frame);
            }
        });
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        if !self.given {
            self.desk.change(|state| {
                state.key |= self.key;
                state.out -= 1;
            });
        }
    }
}
