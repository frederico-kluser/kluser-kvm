//! O processo inteiro, com pipes, threads e relógio de verdade. Teclado, mouse e aplicativos são simulados.

use std::io::{PipeWriter, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use kkvm_ipc::{Beat, Ending, Event, Frames, Opening, Order, Rehearsal, frame};
use kkvm_lab::Desk;
use kkvm_platform::{Availability, DeviceError, Function, Held, InjectError, KeyUsage, Phase};
use kkvm_session::Role;
use kkvm_wire::{PointerMode, StopReason};

const EXIT: KeyUsage = KeyUsage::keyboard(0x41);
const A: KeyUsage = KeyUsage::keyboard(0x04);
const MS: Duration = Duration::from_millis(1);
/// Folga para uma máquina ocupada. Os prazos exatos são conferidos em tempo virtual.
const PATIENCE: Duration = Duration::from_secs(20);

type Pipe = Arc<Mutex<Option<PipeWriter>>>;

fn send(pipe: &Pipe, order: &Order) {
    if let Some(pipe) = &mut *pipe.lock().expect("pipe") {
        // O processo pode já ter terminado.
        let _ = pipe.write_all(&frame(order));
    }
}

/// O processo e o painel dele.
struct Agent {
    desk: Desk,
    orders: Pipe,
    events: Receiver<Event>,
    /// Painel vivo: enquanto for verdade, os sinais de vida continuam.
    alive: Arc<AtomicBool>,
    aborted: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Agent {
    fn start(desk: Desk) -> (Self, Receiver<Order>) {
        let (order_in, order_out) = std::io::pipe().expect("pipe");
        let (event_in, event_out) = std::io::pipe().expect("pipe");
        let aborted = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&aborted);
        let platform = desk.platform();
        let thread = std::thread::spawn(move || {
            kkvm_agent::serve(platform, order_in, event_out, move || {
                flag.store(true, Ordering::Relaxed);
            });
        });
        let (to_panel, events) = channel();
        let (to_peer, packets) = channel();
        std::thread::spawn(move || listen(event_in, &to_panel, &to_peer));
        let agent = Self {
            desk,
            orders: Arc::new(Mutex::new(Some(order_out))),
            events,
            alive: Arc::new(AtomicBool::new(true)),
            aborted,
            thread: Some(thread),
        };
        agent.beat();
        (agent, packets)
    }

    fn beat(&self) {
        let (alive, orders) = (Arc::clone(&self.alive), Arc::clone(&self.orders));
        std::thread::spawn(move || {
            for n in 1.. {
                std::thread::sleep(50 * MS);
                if orders.lock().expect("pipe").is_none() {
                    return;
                }
                if alive.load(Ordering::Relaxed) {
                    let beat = Beat {
                        interface: n,
                        network: n,
                    };
                    send(&orders, &Order::Alive(beat));
                }
            }
        });
    }

    fn order(&self, order: Order) {
        send(&self.orders, &order);
    }

    fn close_pipe(&self) {
        self.orders.lock().expect("pipe").take();
    }

    /// Espera um acontecimento, ignorando os outros.
    fn expect<T>(&self, what: &str, pick: impl Fn(&Event) -> Option<T>) -> T {
        let deadline = Instant::now() + PATIENCE;
        let mut others = Vec::new();
        loop {
            match self.events.recv_timeout(deadline - Instant::now()) {
                Ok(event) => match pick(&event) {
                    Some(value) => return value,
                    None => others.push(event),
                },
                Err(RecvTimeoutError::Timeout) => panic!("esperando {what}: {others:?}"),
                Err(RecvTimeoutError::Disconnected) => panic!("terminou sem {what}: {others:?}"),
            }
        }
    }

    fn ended(&self) -> Ending {
        self.expect("fim", |e| match e {
            Event::Ended(ending) => Some(*ending),
            _ => None,
        })
    }

    /// O processo termina sozinho depois da sessão.
    fn exits(&mut self) {
        let thread = self.thread.take().expect("processo");
        let deadline = Instant::now() + PATIENCE;
        while !thread.is_finished() {
            assert!(Instant::now() < deadline, "o processo não terminou");
            std::thread::sleep(MS);
        }
        thread.join().expect("processo");
        assert!(!self.aborted.load(Ordering::Relaxed));
        assert!(!self.desk.is_watched());
    }
}

fn listen(mut input: impl Read, panel: &Sender<Event>, peer: &Sender<Order>) {
    let mut frames = Frames::default();
    let mut chunk = [0; 4_096];
    while let Ok(n) = input.read(&mut chunk)
        && n > 0
    {
        frames.push(&chunk[..n]);
        while let Some(event) = frames.pop().expect("evento") {
            // Quem escuta pode já ter ido embora.
            let _ = match event {
                Event::Packet(lane, bytes) => peer.send(Order::Packet(lane, bytes)).is_ok(),
                event => panel.send(event).is_ok(),
            };
        }
    }
}

/// Dois processos ligados, com o controle em curso.
fn pair() -> (Agent, Agent) {
    let (a, from_a) = Agent::start(Desk::new());
    let (b, from_b) = Agent::start(Desk::new());
    for (agent, role) in [(&a, Role::Controller), (&b, Role::Receiver)] {
        agent.order(Order::Open(Opening {
            role,
            generation: 1,
            key: EXIT,
        }));
    }
    // Como na conexão de verdade, nenhum pacote chega a um processo antes da abertura dele.
    for (packets, to) in [(from_a, &b), (from_b, &a)] {
        let orders = Arc::clone(&to.orders);
        std::thread::spawn(move || packets.iter().for_each(|order| send(&orders, &order)));
    }
    b.expect("preparo", |e| matches!(e, Event::Prepared(_)).then_some(()));
    b.order(Order::Admit);
    a.order(Order::Rehearse);
    let step = |wanted: Rehearsal| {
        a.expect("ensaio", |e| (*e == Event::Rehearsal(wanted)).then_some(()));
    };
    step(Rehearsal::Listening);
    a.desk.tap(EXIT);
    step(Rehearsal::Proven);
    a.order(Order::Arm(PointerMode::Relative));
    for agent in [&a, &b] {
        agent.expect("início", |e| (*e == Event::Active).then_some(()));
    }
    (a, b)
}

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !done() {
        assert!(Instant::now() < deadline, "esperando {what}");
        std::thread::sleep(MS);
    }
}

#[test]
fn diagnostico_e_pedido_de_permissao() {
    let desk = Desk::new();
    desk.refuse(Function::Receive, Some(DeviceError::Permission));
    let (mut agent, _packets) = Agent::start(desk);
    let receive = |agent: &Agent| {
        agent.expect("diagnóstico", |e| match e {
            Event::Capabilities(_, list) => {
                assert_eq!(list.len(), Function::ALL.len());
                list.iter()
                    .find(|c| c.function == Function::Receive)
                    .map(|c| (c.availability, c.help.is_some()))
            }
            _ => None,
        })
    };
    agent.order(Order::Diagnose);
    assert_eq!(receive(&agent), (Availability::Denied, true));
    agent.order(Order::Request(Function::Receive));
    assert_eq!(receive(&agent), (Availability::Granted, false));
    agent.close_pipe();
    agent.exits();
}

#[test]
fn sessao_inteira_e_dois_processos_que_terminam() {
    let (mut a, mut b) = pair();
    for _ in 0..50 {
        a.desk.tap(A);
        a.desk.motion(256, 256);
    }
    wait_for("teclas em B", || b.desk.cursor() == (50 * 256, 50 * 256));
    assert_eq!(b.desk.seen().len(), 100);
    a.desk.tap(EXIT);
    let (end_a, end_b) = (a.ended(), b.ended());
    assert_eq!(
        (end_a.reason, end_a.by_peer),
        (StopReason::ControllerExit, false)
    );
    assert_eq!(
        (end_b.reason, end_b.by_peer),
        (StopReason::ControllerExit, true)
    );
    assert_eq!((end_a.tally.edges, end_b.tally.edges), (100, 100));
    a.exits();
    b.exits();
}

#[test]
fn painel_que_para_de_responder_devolve_o_uso_local() {
    let (mut a, mut b) = pair();
    a.desk.hold(Held::Key(A), Phase::Down);
    wait_for("tecla em B", || !b.desk.pressed().is_empty());
    a.alive.store(false, Ordering::Relaxed);
    assert_eq!(a.ended().reason, StopReason::ProcessLost);
    assert_eq!(b.ended().released, 1);
    assert_eq!(b.desk.pressed(), []);
    a.desk.hold(Held::Key(A), Phase::Up);
    a.exits();
    b.exits();
    a.desk.tap(A);
    assert_eq!(a.desk.seen().len(), 2, "o teclado é de A outra vez");
}

#[test]
fn pipe_fechado_solta_tudo() {
    let (mut a, mut b) = pair();
    a.desk.hold(Held::Key(A), Phase::Down);
    wait_for("tecla em B", || !b.desk.pressed().is_empty());
    // O painel de B morre. Não há mais ninguém para mandar soltar.
    b.close_pipe();
    b.exits();
    assert_eq!(b.desk.pressed(), []);
    assert_eq!(b.ended().reason, StopReason::ProcessLost);
    assert_eq!(a.ended().reason, StopReason::ProcessLost);
    a.desk.hold(Held::Key(A), Phase::Up);
    a.exits();
}

#[test]
fn processo_novo_solta_o_que_outro_deixou() {
    let desk = Desk::new();
    let mut hands = desk.platform().injector(&Default::default()).expect("mãos");
    hands.key(A, Phase::Down, false).expect("tecla");
    hands.button(2, Phase::Down).expect("botão");
    drop(hands);
    let (mut agent, _packets) = Agent::start(desk);
    agent.order(Order::Release(vec![Held::Key(A), Held::Button(2)]));
    let end = agent.ended();
    assert_eq!((end.released, end.kept, end.failed), (2, 0, 0));
    assert_eq!(agent.desk.pressed(), []);
    agent.exits();
}

#[test]
fn soltura_recusada_e_tentada_ate_dar_certo() {
    let held = vec![Held::Key(A)];
    let stuck = || {
        let desk = Desk::new();
        let mut hands = desk.platform().injector(&Default::default()).expect("mãos");
        hands.key(A, Phase::Down, false).expect("tecla");
        drop(hands);
        desk.fail_injection(Some(InjectError::Rejected));
        let (agent, _packets) = Agent::start(desk);
        agent.order(Order::Release(held.clone()));
        std::thread::sleep(700 * MS);
        assert_eq!(agent.desk.pressed(), held);
        assert!(agent.events.try_recv().is_err(), "desistiu cedo");
        agent
    };
    let mut agent = stuck();
    agent.desk.fail_injection(None);
    let end = agent.ended();
    assert_eq!((end.released, end.kept, end.failed), (1, 0, 0));
    assert_eq!(agent.desk.pressed(), []);
    agent.exits();

    let mut agent = stuck();
    agent.close_pipe();
    let end = agent.ended();
    assert_eq!((end.released, end.kept, end.failed), (0, 0, 1));
    agent.exits();
}

#[test]
fn thread_principal_travada_derruba_o_processo() {
    let (a, b) = pair();
    b.desk.stall(PATIENCE);
    a.desk.tap(A);
    wait_for("abort", || b.aborted.load(Ordering::Relaxed));
    // Aqui o processo de verdade já teria terminado. O par percebe pelo silêncio.
    assert!([StopReason::Timeout, StopReason::ProcessLost].contains(&a.ended().reason));
}
