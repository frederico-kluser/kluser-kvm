//! Mostrar: as vezes vão para o processo e os quadros voltam dele.

use std::collections::VecDeque;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use kkvm_media::{Closer, Coded, End, Outlet, Turn};

use super::clock;
use super::helper::Helper;
use crate::protocol::{Event, Order, receive, send};

/// Vezes que o processo ainda não respondeu, da mais antiga à mais nova.
#[derive(Clone, Default)]
struct Turns(Arc<Mutex<VecDeque<Turn>>>);

impl Turns {
    fn push(&self, turn: Turn) {
        let mut turns = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        turns.push_back(turn);
    }

    fn pop(&self) -> Option<Turn> {
        let mut turns = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        turns.pop_front()
    }
}

pub(super) fn run(helper: Helper, link: UnixStream, outlet: Outlet) -> Closer {
    let helper = Arc::new(helper);
    let turns = Turns::default();
    match link.try_clone() {
        Ok(asks) => {
            let (helper, outlet, turns) = (helper.clone(), outlet.clone(), turns.clone());
            thread::spawn(move || {
                ask(asks, &outlet, &turns);
                // Ninguém mais quer a imagem, ou o processo não ouve.
                helper.stop();
            });
        }
        // O processo cai, e a leitura abaixo termina.
        Err(_) => helper.stop(),
    }
    let reader = helper.clone();
    thread::spawn(move || {
        // Sem um motivo do processo, ele caiu.
        outlet.end(hear(link, &outlet, &turns).unwrap_or(End::Failed));
        reader.stop();
    });
    Closer::new(move || helper.stop())
}

/// Passa adiante cada vez que a conexão dá.
fn ask(mut link: UnixStream, outlet: &Outlet, turns: &Turns) {
    while let Some(turn) = outlet.turn() {
        let order = Order::Turn {
            key: turn.key,
            quality: turn.quality,
        };
        // Antes de pedir, para a resposta já achar a vez.
        turns.push(turn);
        if send(&mut link, &order).is_err() {
            return;
        }
    }
}

/// Entrega o que o processo manda até ele dizer por que parou.
fn hear(mut link: UnixStream, outlet: &Outlet, turns: &Turns) -> Option<End> {
    loop {
        match receive(&mut link).ok()? {
            Event::Chosen(area) => outlet.chosen(area),
            Event::Coded { key, at, bytes } => {
                let at = clock::to_instant(at);
                turns.pop()?.give(Coded { key, at, bytes });
            }
            Event::Skipped => drop(turns.pop()?),
            Event::Ended(why) => return Some(why),
            Event::Able(_) | Event::Opened(_) | Event::Rejected => return None,
        }
    }
}
