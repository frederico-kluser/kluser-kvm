//! O portal, o compositor e a janela só avisam. Uma thread decide o que comprimir e o que entregar.

use std::io;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Instant;

use kkvm_media::{End, Format};
use kkvm_media_linux::clock;
use kkvm_media_linux::protocol::{Event, Order, send};

use super::node::Node;
use super::press::Press;
use super::source::{self, Image, Source};
use super::{Choice, listen, outputs, portal};
use crate::flow::{Ask, Flow, Sign, Step};

#[derive(Default)]
struct Shared {
    flow: Mutex<Flow<Image>>,
    changed: Condvar,
}

impl Shared {
    fn update<T>(&self, change: impl FnOnce(&mut Flow<Image>) -> T) -> T {
        let result = change(&mut self.flow.lock().unwrap_or_else(PoisonError::into_inner));
        self.changed.notify_one();
        result
    }

    fn warn(&self, sign: Sign) {
        self.update(|flow| flow.warn(sign, Instant::now()));
    }

    fn next(&self) -> Step<Image> {
        let mut flow = self.flow.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            flow = match flow.next(Instant::now()) {
                Step::Wait(None) => self
                    .changed
                    .wait(flow)
                    .unwrap_or_else(PoisonError::into_inner),
                Step::Wait(Some(at)) => {
                    self.changed
                        .wait_timeout(flow, at.saturating_duration_since(Instant::now()))
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
                step => return step,
            };
        }
    }
}

pub(super) fn run(mut link: UnixStream, format: Format) {
    let state = Arc::new(Shared::default());
    let Ok(orders) = link.try_clone() else { return };
    let asks = state.clone();
    listen(orders, move |order| match order {
        Order::Turn { key, quality } => asks.update(|flow| flow.ask(Ask { key, quality })),
        Order::Open { .. } => super::end_now(),
    });
    let setup = state.clone();
    std::thread::spawn(move || {
        if let Err(why) = session(&setup) {
            setup.update(|flow| flow.end(why));
        }
    });
    let _ = work(&mut link, format, &state);
}

fn session(state: &Arc<Shared>) -> Result<(), End> {
    gst::init().map_err(|_| End::Unsupported)?;
    let changes = state.clone();
    outputs::watch(move |outputs| changes.update(|flow| flow.arrange(outputs, Instant::now())));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| End::Failed)?;
    let capture = state.clone();
    let ready = move |choice| {
        std::thread::spawn(move || {
            if let Err(sign) = start(&capture, choice) {
                capture.warn(sign);
            }
        });
    };
    runtime.block_on(portal::choose(ready, |sign| state.warn(sign)))
}

fn start(state: &Arc<Shared>, choice: Choice) -> Result<(), Sign> {
    state.update(|flow| flow.choose(choice.area, Instant::now()));
    let gone = state.clone();
    let node = Node::find(&choice, move || gone.warn(Sign::Removed)).ok_or(Sign::Removed)?;
    let images = state.clone();
    let failed = state.clone();
    let _source = Source::open(
        &choice.remote,
        node.serial,
        &source::offer(None),
        move |shot| drop(images.update(|flow| flow.show(shot))),
        move || failed.warn(Sign::Broken),
    )
    .ok_or(Sign::Broken)?;
    // Mantém nó, descritor e captura vivos até o fim do processo, mesmo durante uma pausa da rede.
    loop {
        std::thread::park();
    }
}

fn work(link: &mut UnixStream, format: Format, state: &Shared) -> io::Result<()> {
    let mut press = Press::new(format);
    loop {
        let event = match state.next() {
            Step::Wait(_) => continue,
            Step::Tell { unused, area } => {
                for _ in 0..unused {
                    send(link, &Event::Skipped)?;
                }
                Event::Chosen(area)
            }
            Step::End(why) => return send(link, &Event::Ended(why)),
            Step::Encode {
                image,
                new,
                key,
                quality,
                at,
            } => {
                let Some(frame) = press.encode(image, new, key, quality) else {
                    return send(link, &Event::Ended(End::Failed));
                };
                if state.update(|flow| flow.stopped()) {
                    continue;
                }
                Event::Coded {
                    key: frame.key,
                    bytes: frame.bytes.into(),
                    at: clock::from_instant(at),
                }
            }
        };
        send(link, &event)?;
    }
}
