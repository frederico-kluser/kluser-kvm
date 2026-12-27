//! O processo mínimo de verdade nos dois computadores, cada um com um painel simulado. Os pacotes
//! passam de um painel ao outro sem rede no meio.

use std::io::{PipeReader, PipeWriter, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use kkvm_ipc::{Beat, Ending, Event, Frames, Opening, Order, Rehearsal, frame};
use kkvm_platform::{Limitation, Platform};
use kkvm_session::Role;
use kkvm_wire::PointerMode;

use super::{F8, F9, PATIENCE, until};

/// Cadência dos sinais de vida do painel, bem abaixo do prazo em que a vigia o dá por morto.
const BEAT: Duration = Duration::from_millis(50);

type Orders = Arc<Mutex<PipeWriter>>;

/// O processo que opera a entrada e o painel dele.
pub struct Agent {
    orders: Orders,
    events: Receiver<Event>,
    aborted: Arc<AtomicBool>,
    process: JoinHandle<()>,
}

/// Falso quando o processo já terminou.
fn send(orders: &Orders, order: &Order) -> bool {
    orders.lock().unwrap().write_all(&frame(order)).is_ok()
}

impl Agent {
    /// Liga o processo a um painel que só dá sinais de vida. Devolve também o que sai para o par.
    pub fn start(platform: Box<dyn Platform>) -> (Self, Receiver<Order>) {
        let (order_in, order_out) = std::io::pipe().unwrap();
        let (event_in, event_out) = std::io::pipe().unwrap();
        let aborted = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&aborted);
        let process = std::thread::spawn(move || {
            kkvm_agent::serve(platform, order_in, event_out, move || {
                flag.store(true, Ordering::Relaxed);
            });
        });
        let (panel, events) = channel();
        let (peer, packets) = channel();
        std::thread::spawn(move || listen(event_in, &panel, &peer));
        let orders = Arc::new(Mutex::new(order_out));
        let beating = Arc::clone(&orders);
        std::thread::spawn(move || {
            let mut beat = Beat::default();
            while send(&beating, &Order::Alive(beat)) {
                std::thread::sleep(BEAT);
                beat.interface += 1;
                beat.network += 1;
            }
        });
        let agent = Self {
            orders,
            events,
            aborted,
            process,
        };
        (agent, packets)
    }

    pub fn order(&self, order: Order) {
        assert!(send(&self.orders, &order), "o processo já terminou");
    }

    /// Espera um acontecimento e devolve o que ele traz.
    pub fn expect<T>(&self, what: &str, pick: impl Fn(&Event) -> Option<T>) -> T {
        let deadline = Instant::now() + PATIENCE;
        let mut others = Vec::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.events.recv_timeout(left) {
                Ok(event) => match pick(&event) {
                    Some(value) => return value,
                    None => others.push(event),
                },
                Err(RecvTimeoutError::Timeout) => panic!("não veio {what}: {others:?}"),
                Err(RecvTimeoutError::Disconnected) => panic!("terminou sem {what}: {others:?}"),
            }
        }
    }

    /// Se um acontecimento vem a tempo. Os outros são descartados.
    pub fn sees(&self, wanted: &Event, within: Duration) -> bool {
        let deadline = Instant::now() + within;
        let left = || deadline.saturating_duration_since(Instant::now());
        std::iter::from_fn(|| self.events.recv_timeout(left()).ok()).any(|event| event == *wanted)
    }

    pub fn saw(&self, wanted: &Event) {
        self.expect(&format!("{wanted:?}"), |event| {
            (event == wanted).then_some(())
        });
    }

    /// Espera o dispositivo ficar pronto e devolve o que a pessoa precisa saber dele.
    pub fn prepared(&self) -> Vec<Limitation> {
        self.expect("preparo", |event| match event {
            Event::Prepared(limitations) => Some(limitations.clone()),
            _ => None,
        })
    }

    pub fn ended(&self) -> Ending {
        self.expect("fim", |event| match event {
            Event::Ended(ending) => Some(*ending),
            _ => None,
        })
    }

    /// O processo termina sozinho, sem que a vigia precise derrubá-lo.
    pub fn exits(self) {
        until("fim do processo", || self.process.is_finished());
        self.process.join().unwrap();
        assert!(!self.aborted.load(Ordering::Relaxed));
    }
}

fn listen(mut input: PipeReader, panel: &Sender<Event>, peer: &Sender<Order>) {
    let mut frames = Frames::default();
    let mut chunk = [0; 4_096];
    while let Ok(read @ 1..) = input.read(&mut chunk) {
        frames.push(&chunk[..read]);
        while let Some(event) = frames.pop().unwrap() {
            // Quem escutava pode já ter ido embora.
            let _ = match event {
                Event::Packet(lane, bytes) => peer.send(Order::Packet(lane, bytes)).is_ok(),
                event => panel.send(event).is_ok(),
            };
        }
    }
}

/// Dois computadores ligados. Quem recebe já pode receber; `rehearse` ensaia a tecla de saída em
/// quem controla, e `cross` faz o que mais a pessoa precisar fazer para começar.
///
/// Cada um tem a própria tecla de saída: F8 em quem controla, F9 em quem recebe.
pub fn controlling(
    near: Box<dyn Platform>,
    far: Box<dyn Platform>,
    rehearse: impl FnOnce(&Agent),
    cross: impl FnOnce(&Agent),
) -> (Agent, Agent) {
    let (near, from_near) = Agent::start(near);
    let (far, from_far) = Agent::start(far);
    for (packets, to) in [(from_near, &far), (from_far, &near)] {
        let orders = Arc::clone(&to.orders);
        std::thread::spawn(move || packets.iter().all(|order| send(&orders, &order)));
    }
    for (agent, role, key) in [(&near, Role::Controller, F8), (&far, Role::Receiver, F9)] {
        agent.order(Order::Open(Opening {
            role,
            generation: 1,
            key,
        }));
    }
    far.prepared();
    far.order(Order::Admit);
    near.order(Order::Rehearse);
    rehearse(&near);
    near.saw(&Event::Rehearsal(Rehearsal::Proven));
    near.order(Order::Arm(PointerMode::Relative));
    cross(&near);
    near.saw(&Event::Active);
    far.saw(&Event::Active);
    (near, far)
}
