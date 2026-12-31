//! Os dois papéis frente a frente, em tempo virtual, com computadores e rede simulados.
//!
//! Só a abertura de dispositivos usa outra thread, como no processo de verdade. O relógio fica parado enquanto
//! ela responde, então o resultado não depende da máquina.

use std::sync::mpsc::Receiver;
use std::time::Duration;

use kkvm_ipc::{Bytes, Ending, Event, Opening, Order, Rehearsal, Sight, View, Waiting};
use kkvm_lab::{Action, Conditions, Desk, Load, Net, Profile, Seen};
use kkvm_platform::{
    DeviceError, Function, Held, InjectError, KeyUsage, Monitor, Phase, ScrollUnit, TapState,
};
use kkvm_session::Role;
use kkvm_wire::{Anchor, Body, Formats, Lane, Packet, PointerMode, StopReason, VideoStep};

use crate::line::{Inbox, Input, Outbox};
use crate::{Core, Time};

const EXIT: KeyUsage = KeyUsage::keyboard(0x41);
const A: KeyUsage = KeyUsage::keyboard(0x04);
const B: KeyUsage = KeyUsage::keyboard(0x05);
const GENERATION: u32 = 7;
const MS: Duration = Duration::from_millis(1);

/// Um computador e o processo que roda nele.
struct Node {
    desk: Desk,
    core: Core,
    inbox: Inbox,
    events: Receiver<Event>,
    /// Tudo o que o painel ouviu, menos pacotes, pulsos e diário.
    heard: Vec<Event>,
    /// Diário de teclas, como o painel o guarda.
    journal: Vec<Held>,
}

impl Node {
    fn new(role: Role, seed: u64) -> Self {
        let desk = Desk::new();
        let (out, events) = Outbox::new();
        let opening = Opening {
            role,
            generation: GENERATION,
            key: EXIT,
        };
        let (core, inbox) = Core::new(Some(desk.platform()), opening, out, seed);
        Self {
            desk,
            core,
            inbox,
            events,
            heard: Vec::new(),
            journal: Vec::new(),
        }
    }

    fn order(&self, order: Order) {
        self.inbox.put(Input::Order(order));
    }

    fn ended(&self) -> Option<Ending> {
        self.heard.iter().find_map(|e| match e {
            Event::Ended(ending) => Some(*ending),
            _ => None,
        })
    }
}

type Mail = (Lane, Vec<u8>);

/// Um sentido do transporte: a via confiável não perde nem inverte, as outras sim.
struct Way {
    reliable: Net<Mail>,
    lossy: Net<Mail>,
}

struct Pair {
    a: Node,
    b: Node,
    to_a: Way,
    to_b: Way,
    now: Time,
}

fn way(seed: u64, conditions: Conditions) -> Way {
    let calm = Conditions {
        jitter: Duration::ZERO,
        loss: 0.0,
        duplicate: 0.0,
        ..conditions
    };
    Way {
        reliable: Net::new(seed, calm),
        lossy: Net::new(seed ^ 1, conditions),
    }
}

impl Pair {
    fn new(conditions: Conditions) -> Self {
        let b = Node::new(Role::Receiver, 22);
        b.order(Order::Admit);
        Self {
            a: Node::new(Role::Controller, 11),
            b,
            to_a: way(33, conditions),
            to_b: way(44, conditions),
            now: Time::ZERO,
        }
    }

    /// Uma volta nos dois lados, sem avançar o relógio. `wait` é tempo de verdade, para a thread que abre
    /// dispositivos.
    fn turn(&mut self, wait: Duration) {
        let now = self.now;
        for (node, way) in [(&mut self.a, &mut self.to_a), (&mut self.b, &mut self.to_b)] {
            for net in [&mut way.reliable, &mut way.lossy] {
                while let Some((lane, bytes)) = net.receive(now) {
                    node.order(Order::Packet(lane, Bytes(bytes)));
                }
            }
        }
        for (node, way) in [(&mut self.a, &mut self.to_b), (&mut self.b, &mut self.to_a)] {
            if !node.core.side.done() {
                node.core.turn(wait, || now);
            }
            for event in node.events.try_iter() {
                match event {
                    Event::Packet(lane, Bytes(bytes)) => {
                        let net = match lane {
                            Lane::Input => &mut way.reliable,
                            _ => &mut way.lossy,
                        };
                        net.send(now, bytes.len(), (lane, bytes));
                    }
                    Event::Alive(..) => {}
                    Event::Holding(held, down) => {
                        node.journal.retain(|h| *h != held);
                        if down {
                            node.journal.push(held);
                        }
                    }
                    event => node.heard.push(event),
                }
            }
        }
    }

    /// Avança o relógio até `until`, parando em cada instante com algo a fazer.
    fn run_to(&mut self, until: Time) {
        loop {
            self.turn(Duration::ZERO);
            let nets = [&self.to_a, &self.to_b];
            let next = [&self.a, &self.b]
                .into_iter()
                .map(|n| n.core.side.deadline(self.now))
                .chain(
                    nets.into_iter()
                        .flat_map(|w| [w.reliable.next_arrival(), w.lossy.next_arrival()])
                        .flatten(),
                )
                .min()
                .unwrap_or(until);
            if self.now >= until {
                return;
            }
            // Um prazo que já venceu avança o mínimo, para o ensaio nunca parar no lugar.
            self.now = next.max(self.now + Duration::from_micros(50)).min(until);
        }
    }

    fn run(&mut self, time: Duration) {
        self.run_to(self.now + time);
    }

    /// Espera, em tempo de verdade e com o relógio parado, a thread de dispositivos responder.
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        for _ in 0..500 {
            if done(self) {
                return;
            }
            self.turn(Duration::from_millis(10));
        }
        panic!("esperando {what}: {:?} {:?}", self.a.heard, self.b.heard);
    }

    /// Ensaia a tecla de saída e começa a controlar.
    fn start(&mut self, mode: PointerMode) {
        self.until("preparar", |p| {
            p.b.heard.iter().any(|e| matches!(e, Event::Prepared(_)))
        });
        self.run(50 * MS);
        self.a.order(Order::Rehearse);
        self.until("ensaio", |p| {
            p.a.heard.contains(&Event::Rehearsal(Rehearsal::Listening))
        });
        self.a.desk.tap(EXIT);
        self.run(5 * MS);
        assert!(p_heard(&self.a, Rehearsal::Proven), "{:?}", self.a.heard);
        self.a.order(Order::Arm(mode));
        self.until("captura", |p| {
            p.a.heard.iter().any(|e| matches!(e, Event::Prepared(_)))
        });
        self.run(50 * MS);
        assert!(self.a.heard.contains(&Event::Active), "{:?}", self.a.heard);
        assert!(self.b.heard.contains(&Event::Active), "{:?}", self.b.heard);
        assert_eq!(self.a.desk.seen(), [], "o ensaio não chega aos aplicativos");
    }

    fn relative(conditions: Conditions) -> Self {
        let mut pair = Self::new(conditions);
        pair.start(PointerMode::Relative);
        pair
    }

    /// As duas pontas terminaram, com nada preso e o uso local de volta.
    fn assert_clean(&self, reason: StopReason, by_a: bool) {
        let (a, b) = (self.a.ended(), self.b.ended());
        let (a, b) = (a.expect("fim em A"), b.expect("fim em B"));
        assert_eq!((a.reason, b.reason), (reason, reason));
        assert_eq!((a.by_peer, b.by_peer), (!by_a, by_a));
        self.assert_nothing_left();
    }

    fn assert_nothing_left(&self) {
        for node in [&self.a, &self.b] {
            assert_eq!(node.desk.pressed(), [], "nada preso");
            assert_eq!(node.journal, [], "diário vazio");
            assert!(node.core.side.done());
        }
        assert!(!self.b.desk.is_watched());
    }
}

fn p_heard(node: &Node, step: Rehearsal) -> bool {
    node.heard.contains(&Event::Rehearsal(step))
}

fn down(key: KeyUsage) -> Seen {
    Seen::Held(Held::Key(key), Phase::Down)
}

fn up(key: KeyUsage) -> Seen {
    Seen::Held(Held::Key(key), Phase::Up)
}

#[test]
fn do_ensaio_a_saida() {
    let mut pair = Pair::relative(Conditions::default());
    pair.a.desk.tap(A);
    pair.a.desk.motion(2_560, -512);
    pair.a.desk.scroll(0, -120, ScrollUnit::Notch120);
    pair.run(20 * MS);
    assert_eq!(pair.a.desk.seen(), [], "nada vaza para A");
    let wheel = Seen::Scroll(0, -120, ScrollUnit::Notch120);
    assert_eq!(pair.b.desk.seen(), [down(A), up(A), wheel]);
    assert_eq!(pair.b.desk.cursor(), (2_560, -512));
    assert_eq!(pair.a.desk.cursor(), (0, 0), "o ponteiro de A fica parado");

    pair.a.desk.tap(EXIT);
    pair.a.desk.tap(B);
    assert_eq!(
        pair.a.desk.seen(),
        [down(B), up(B)],
        "o uso local volta no mesmo evento"
    );
    pair.run(20 * MS);
    pair.assert_clean(StopReason::ControllerExit, true);
    assert_eq!(pair.b.desk.seen(), [], "nada chega a B depois da saída");
    assert!(!pair.a.desk.is_watched(), "captura desinstalada");
}

#[test]
fn sair_com_teclas_e_botao_mantidos_solta_tudo_em_b() {
    let mut pair = Pair::relative(Conditions::default());
    for held in [Held::Key(A), Held::Key(B), Held::Button(1)] {
        pair.a.desk.hold(held, Phase::Down);
    }
    pair.run(20 * MS);
    assert_eq!(pair.b.desk.pressed().len(), 3);
    assert_eq!(
        pair.b.journal.len(),
        3,
        "o painel sabe o que está pressionado"
    );
    pair.a.desk.hold(Held::Key(EXIT), Phase::Down);
    pair.run(5 * MS);
    assert_eq!(pair.b.ended().map(|e| e.released), Some(3));
    assert_eq!(pair.b.desk.pressed(), []);
    // A pessoa ainda segura as teclas: a captura fica só para consumir as solturas.
    pair.a.desk.seen();
    assert!(pair.a.desk.is_watched());
    for held in [Held::Key(A), Held::Button(1), Held::Key(B), Held::Key(EXIT)] {
        pair.a.desk.hold(held, Phase::Up);
    }
    pair.run(50 * MS);
    assert_eq!(pair.a.desk.seen(), [], "solturas órfãs não chegam a A");
    assert!(!pair.a.desk.is_watched());
    pair.assert_clean(StopReason::ControllerExit, true);
}

#[test]
fn quem_recebe_para_com_uma_tecla() {
    let mut pair = Pair::relative(Conditions::default());
    pair.a.desk.hold(Held::Key(A), Phase::Down);
    pair.run(10 * MS);
    pair.b.desk.tap(EXIT);
    pair.run(10 * MS);
    assert_eq!(pair.b.ended().map(|e| e.released), Some(1));
    pair.a.desk.hold(Held::Key(A), Phase::Up);
    pair.run(50 * MS);
    pair.assert_clean(StopReason::ReceiverStop, false);
}

#[test]
fn tecla_disputada_fica_com_quem_esta_na_frente_do_computador() {
    let mut pair = Pair::relative(Conditions::default());
    pair.a.desk.hold(Held::Key(A), Phase::Down);
    pair.run(10 * MS);
    pair.b.desk.hold(Held::Key(A), Phase::Down);
    pair.run(10 * MS);
    let ended = pair.b.ended().expect("fim em B");
    assert_eq!(ended.reason, StopReason::LocalConflict);
    assert_eq!(pair.b.desk.pressed(), [Held::Key(A)], "é da pessoa daqui");
}

#[test]
fn a_captura_reserva_tempo_para_acordar_e_devolver_o_uso_local() {
    let mut pair = Pair::relative(Conditions::default());
    // A última prova acaba de chegar. Deixe de entregar tudo que vem de B.
    pair.run(200 * MS);
    let cut = pair.now;
    let silence = Conditions {
        loss: 1.0,
        ..Conditions::default()
    };
    pair.to_a.reliable.set(silence);
    pair.to_a.lossy.set(silence);

    pair.run(450 * MS);
    assert!(pair.a.ended().is_none());
    assert!(pair.a.desk.released_at().is_none());
    // Não acorde o agente a cada milissegundo. É ele que precisa pedir
    // uma volta com antecedência, mesmo sem outro pulso a emitir.
    let wake = pair.a.core.side.deadline(pair.now);
    assert!(wake <= cut + 475 * MS);
    pair.run_to(wake);
    assert_eq!(pair.a.ended().unwrap().reason, StopReason::Timeout);
    assert!(pair.a.desk.released_at().is_some());
    pair.a.desk.tap(A);
    assert_eq!(pair.a.desk.seen(), [down(A), up(A)]);
}

#[test]
fn rede_muda_encerra_os_dois_lados_no_prazo() {
    for broken in ["ida", "volta", "ambas"] {
        let mut pair = Pair::relative(Conditions::default());
        pair.a.desk.hold(Held::Key(A), Phase::Down);
        pair.run(200 * MS);
        let cut = pair.now;
        let silence = Conditions {
            loss: 1.0,
            ..Conditions::default()
        };
        if broken != "volta" {
            pair.to_b.reliable.set(silence);
            pair.to_b.lossy.set(silence);
        }
        if broken != "ida" {
            pair.to_a.reliable.set(silence);
            pair.to_a.lossy.set(silence);
        }
        while pair.b.ended().is_none() {
            pair.run(MS);
            assert!(pair.now < cut + 750 * MS, "B não limpou no prazo: {broken}");
        }
        assert_eq!(pair.b.desk.pressed(), []);
        pair.run_to(cut + 750 * MS);
        let ended = pair.a.ended().expect("fim em A");
        assert_eq!(ended.reason, StopReason::Timeout, "{broken}");
        pair.a.desk.hold(Held::Key(A), Phase::Up);
        pair.a.desk.tap(B);
        assert_eq!(pair.a.desk.seen(), [down(B), up(B)], "uso local de volta");
    }
}

/// Sessão longa com perda, atraso variável, repetição e reordenação: nenhuma transição se perde, se repete ou
/// troca de ordem, e o ponteiro termina no mesmo lugar.
#[test]
fn carga_mista_em_rede_ruim() {
    let mut pair = Pair::relative(Conditions {
        delay: 5 * MS,
        jitter: 20 * MS,
        loss: 0.03,
        duplicate: 0.01,
        ..Conditions::default()
    });
    let start = pair.now;
    let mut load = Load::new(Profile::Mixed, 5);
    let (mut sent, mut cursor) = (Vec::new(), (0, 0));
    let act = |pair: &mut Pair, at: Duration, action: Action, sent: &mut Vec<Seen>| {
        pair.run_to(start + at);
        pair.a.desk.act(action);
        match action {
            Action::Key(key, phase) => sent.push(Seen::Held(Held::Key(key), phase)),
            Action::Button(button, phase) => sent.push(Seen::Held(Held::Button(button), phase)),
            Action::Scroll(n) => sent.push(Seen::Scroll(0, n * 120, ScrollUnit::Notch120)),
            Action::Move(..) => {}
        }
    };
    for (at, action) in load.by_ref().take_while(|(at, _)| *at < 20_000 * MS) {
        if let Action::Move(dx, dy) = action {
            cursor = (
                cursor.0 + i64::from(dx) * 256,
                cursor.1 + i64::from(dy) * 256,
            );
        }
        act(&mut pair, at, action, &mut sent);
    }
    for (at, action) in load.finish() {
        act(&mut pair, at, action, &mut sent);
    }
    pair.run(1_000 * MS);
    assert!(pair.a.ended().is_none(), "{:?}", pair.a.ended());
    assert!(sent.len() > 400, "{}", sent.len());
    assert_eq!(pair.b.desk.seen(), sent);
    assert_eq!(pair.b.desk.cursor(), cursor);
    assert_eq!(pair.a.desk.seen(), []);
    pair.a.desk.tap(EXIT);
    pair.run(100 * MS);
    pair.assert_clean(StopReason::ControllerExit, true);
}

#[test]
fn sem_ensaio_comprovado_nao_ha_controle() {
    let mut pair = Pair::new(Conditions::default());
    pair.a.order(Order::Arm(PointerMode::Relative));
    pair.a.order(Order::Prove);
    pair.a.order(Order::Arm(PointerMode::Relative));
    pair.run(100 * MS);
    let only_monitors = |e: &Event| matches!(e, Event::Heard(Body::Geometry { .. }));
    assert!(pair.a.heard.iter().all(only_monitors), "{:?}", pair.a.heard);
    assert!(!pair.a.desk.is_watched());
}

#[test]
fn ensaio_na_janela_so_vale_onde_o_sistema_exige() {
    let mut pair = Pair::new(Conditions::default());
    pair.until("preparar", |p| !p.b.heard.is_empty());
    pair.a.desk.rehearse_in_window();
    pair.a.order(Order::Rehearse);
    pair.until("resposta", |p| p_heard(&p.a, Rehearsal::InWindow));
    pair.a.order(Order::Prove);
    pair.a.order(Order::Arm(PointerMode::Relative));
    pair.until("captura", |p| {
        p.a.heard.iter().any(|e| matches!(e, Event::Prepared(_)))
    });
    pair.run(50 * MS);
    assert!(pair.a.heard.contains(&Event::Active));
}

#[test]
fn tecla_mantida_adia_o_inicio() {
    let mut pair = Pair::new(Conditions::default());
    pair.until("preparar", |p| !p.b.heard.is_empty());
    pair.a.order(Order::Rehearse);
    pair.until("ensaio", |p| p_heard(&p.a, Rehearsal::Listening));
    pair.a.desk.tap(EXIT);
    pair.run(5 * MS);
    pair.a.desk.hold(Held::Key(A), Phase::Down);
    pair.a.order(Order::Arm(PointerMode::Relative));
    pair.until("captura", |p| {
        p.a.heard.contains(&Event::Waiting(Waiting::Neutral))
    });
    pair.run(300 * MS);
    assert!(!pair.a.heard.contains(&Event::Active));
    assert!(!pair.b.heard.contains(&Event::Active));
    pair.a.desk.hold(Held::Key(A), Phase::Up);
    pair.run(50 * MS);
    assert!(pair.a.heard.contains(&Event::Active));
    assert_eq!(pair.a.desk.seen(), [down(A), up(A)], "a tecla era de A");
    assert_eq!(pair.b.desk.seen(), []);
}

#[test]
fn nada_e_admitido_enquanto_quem_recebe_ainda_decide() {
    let mut pair = Pair::new(Conditions::default());
    pair.b = Node::new(Role::Receiver, 22);
    pair.until("preparar", |p| !p.b.heard.is_empty());
    pair.a.order(Order::Rehearse);
    pair.until("ensaio", |p| p_heard(&p.a, Rehearsal::Listening));
    pair.a.desk.tap(EXIT);
    pair.run(5 * MS);
    pair.a.order(Order::Arm(PointerMode::Relative));
    pair.until("captura", |p| {
        p.a.heard.contains(&Event::Waiting(Waiting::Peer))
    });
    pair.run(2_000 * MS);
    assert!(!pair.a.heard.contains(&Event::Active));
    assert!(pair.b.heard.contains(&Event::Asked), "o painel de B decide");
    pair.a.desk.tap(A);
    assert_eq!(pair.a.desk.seen(), [down(A), up(A)], "ainda é uso local");
    pair.b.order(Order::Admit);
    pair.run(50 * MS);
    assert!(pair.a.heard.contains(&Event::Active));
    assert_eq!(pair.b.desk.seen(), []);
}

#[test]
fn falhas_de_dispositivo_encerram_com_o_motivo() {
    // A captura cai no meio.
    let mut pair = Pair::relative(Conditions::default());
    pair.a
        .desk
        .end_capture(TapState::Lost(DeviceError::Permission));
    pair.run(20 * MS);
    pair.assert_clean(StopReason::CaptureLost, true);
    let device = pair.a.ended().and_then(|e| e.device);
    assert_eq!(device, Some(DeviceError::Permission));

    // O sistema devolve a entrada por conta própria.
    let mut pair = Pair::relative(Conditions::default());
    pair.a.desk.end_capture(TapState::Disengaged);
    pair.run(20 * MS);
    pair.assert_clean(StopReason::CaptureLost, true);
    assert_eq!(pair.a.ended().and_then(|e| e.device), None);

    // A sessão de A é bloqueada.
    let mut pair = Pair::relative(Conditions::default());
    pair.a.desk.change_session();
    pair.run(20 * MS);
    pair.assert_clean(StopReason::SessionChanged, true);

    // A sessão de B é bloqueada.
    let mut pair = Pair::relative(Conditions::default());
    pair.b.desk.change_session();
    pair.run(20 * MS);
    pair.assert_clean(StopReason::SessionChanged, false);

    // B deixa de aceitar o que é aplicado, e a limpeza também falha.
    let mut pair = Pair::relative(Conditions::default());
    pair.a.desk.hold(Held::Key(A), Phase::Down);
    pair.run(10 * MS);
    pair.b.desk.fail_injection(Some(InjectError::Rejected));
    pair.a.desk.hold(Held::Key(A), Phase::Up);
    pair.run(20 * MS);
    let ended = pair.b.ended().expect("fim em B");
    assert_eq!((ended.reason, ended.failed), (StopReason::InjectionLost, 1));
    assert_eq!(pair.b.journal, [Held::Key(A)], "o painel sabe o que sobrou");
}

#[test]
fn permissao_recusada_em_b_termina_antes_de_comecar() {
    let mut pair = Pair::new(Conditions::default());
    // O computador recusa a partir daqui; a abertura já pode ter acontecido, então abre outro.
    let desk = Desk::new();
    desk.refuse(Function::Receive, Some(DeviceError::Declined));
    let (out, events) = Outbox::new();
    let opening = Opening {
        role: Role::Receiver,
        generation: GENERATION,
        key: EXIT,
    };
    let (core, inbox) = Core::new(Some(desk.platform()), opening, out, 1);
    pair.b = Node {
        desk,
        core,
        inbox,
        events,
        heard: Vec::new(),
        journal: Vec::new(),
    };
    pair.until("fim em B", |p| p.b.ended().is_some());
    pair.run(20 * MS);
    let ended = pair.b.ended().expect("fim em B");
    assert_eq!(ended.reason, StopReason::InjectionLost);
    assert_eq!(ended.device, Some(DeviceError::Declined));
    assert_eq!(pair.a.ended().map(|e| e.by_peer), Some(true));
}

#[test]
fn parar_antes_de_comecar_nao_deixa_captura() {
    let mut pair = Pair::new(Conditions::default());
    pair.until("preparar", |p| !p.b.heard.is_empty());
    pair.a.order(Order::Rehearse);
    pair.until("ensaio", |p| p_heard(&p.a, Rehearsal::Listening));
    pair.a.order(Order::Stop(StopReason::ControllerExit));
    pair.run(200 * MS);
    pair.until("captura desinstalada", |p| !p.a.desk.is_watched());
    pair.assert_clean(StopReason::ControllerExit, true);
    pair.a.desk.tap(EXIT);
    assert_eq!(
        pair.a.desk.seen(),
        [down(EXIT), up(EXIT)],
        "tudo volta a passar"
    );
}

#[test]
fn so_imagem_recusa_ativacao_mesmo_apos_ordens_de_controle() {
    for role in [Role::Controller, Role::Receiver] {
        let opening = Opening {
            role,
            generation: GENERATION,
            key: EXIT,
        };
        let (out, events) = Outbox::new();
        let (mut core, inbox) = Core::new(None, opening, out, 1);
        let mode = PointerMode::Relative;
        for order in [
            Order::Rehearse,
            Order::Prove,
            Order::Arm(mode),
            Order::Admit,
        ] {
            inbox.put(Input::Order(order));
        }
        let packet = Packet {
            generation: GENERATION,
            seq: 1,
            body: Body::Activate { mode },
        };
        let bytes = packet.encode().expect("pacote").to_vec();
        inbox.put(Input::Order(Order::Packet(Lane::Input, Bytes(bytes))));
        core.turn(Duration::ZERO, || MS);
        assert!(core.side.done());
        let mut refused = false;
        for event in events.try_iter() {
            match event {
                Event::Prepared(_) | Event::Packet(..) => {}
                Event::Ended(end) => {
                    assert_eq!(end.reason, StopReason::Protocol);
                    refused = true;
                }
                other => panic!("evento inesperado em sessão só de imagem: {other:?}"),
            }
        }
        assert!(refused);
    }
}

#[test]
fn quem_recebe_nao_controla_quem_controla() {
    let anchor = Anchor::Relative {
        motion_seq: 0,
        total_x: 0,
        total_y: 0,
    };
    let edge = Body::Key {
        anchor,
        key: A,
        phase: Phase::Down,
    };
    let motion = Body::MotionRelative {
        edge: 0,
        total_x: 1,
        total_y: 1,
    };
    for body in [
        edge,
        motion,
        Body::Activated {
            mode: PointerMode::Relative,
        },
    ] {
        let mut pair = Pair::relative(Conditions::default());
        // Um par adulterado manda entrada de volta, na próxima posição da via.
        let packet = Packet {
            generation: GENERATION,
            seq: 1_000,
            body,
        };
        let bytes = packet.encode().expect("pacote").to_vec();
        pair.a.order(Order::Packet(body.lane(), Bytes(bytes)));
        pair.run(20 * MS);
        assert_eq!(pair.a.ended().map(|e| e.reason), Some(StopReason::Protocol));
        assert_eq!(pair.a.desk.seen(), []);
        assert_eq!(pair.a.desk.pressed(), []);
    }
}

#[test]
fn geracao_antiga_nao_entra() {
    let mut pair = Pair::relative(Conditions::default());
    let packet = Packet {
        generation: GENERATION - 1,
        seq: 1,
        body: Body::Sync { counter: 1 },
    };
    let bytes = packet.encode().expect("pacote").to_vec();
    pair.b.order(Order::Packet(Lane::Input, Bytes(bytes)));
    pair.run(20 * MS);
    pair.assert_clean(StopReason::Protocol, false);
}

#[test]
fn ponteiro_absoluto_segue_a_imagem_e_para_sem_ela() {
    let mut pair = Pair::new(Conditions::default());
    pair.start(PointerMode::Absolute);
    let geometry = pair
        .a
        .heard
        .iter()
        .find_map(|e| match e {
            Event::Heard(Body::Geometry { geometry, .. }) => Some(*geometry),
            _ => None,
        })
        .expect("geometria de B");
    let over = Sight::Over(View {
        geometry,
        monitor: 0,
        width: 960 * 256,
        height: 540 * 256,
    });
    pair.a.order(Order::Sight(over));
    pair.run(5 * MS);
    // A imagem tem metade do tamanho: 96 pixels aqui são 192 lá.
    pair.a.desk.motion(96 * 256, 0);
    pair.a.desk.hold(Held::Button(1), Phase::Down);
    pair.run(20 * MS);
    let (x, y) = pair.b.desk.cursor();
    assert!((x - 1_151 * 256).abs() <= 256, "{}", x as f64 / 256.0);
    assert!((y - 539 * 256).abs() <= 256, "{}", y as f64 / 256.0);
    assert_eq!(pair.b.desk.pressed(), [Held::Button(1)]);
    assert!(pair.a.heard.iter().any(|e| matches!(e, Event::Cursor(..))));

    // A imagem some ou para: soltar ainda vale, clicar não.
    for sight in [Sight::Free, Sight::Frozen] {
        pair.a.order(Order::Sight(sight));
        pair.run(5 * MS);
        pair.a.desk.hold(Held::Button(1), Phase::Up);
        pair.a.desk.hold(Held::Button(1), Phase::Down);
        pair.a.desk.motion(9_999, 9_999);
        pair.run(20 * MS);
        assert_eq!(pair.b.desk.pressed(), []);
        assert_eq!(pair.b.desk.cursor(), (x, y));
        pair.a.desk.hold(Held::Button(1), Phase::Up);
    }

    // Outro monitor entra em B: a geometria muda e a imagem antiga deixa de servir.
    pair.b.desk.seen();
    let mut monitors = vec![Monitor {
        index: 0,
        x: 0,
        y: 0,
        width: 1_280,
        height: 720,
        scale_milli: 2_000,
        primary: true,
    }];
    pair.b.desk.set_monitors(monitors.clone());
    pair.run(600 * MS);
    pair.a.order(Order::Sight(over));
    pair.run(5 * MS);
    pair.a.desk.hold(Held::Button(1), Phase::Down);
    pair.a.desk.hold(Held::Button(1), Phase::Up);
    pair.run(20 * MS);
    assert_eq!(
        pair.b.desk.pressed(),
        [],
        "clique na imagem antiga é ignorado"
    );
    monitors.clear();
    assert!(pair.a.ended().is_none());
}

/// Mesmo com o ponteiro relativo, quem controla pode estar olhando para a imagem.
#[test]
fn com_a_imagem_parada_o_ponteiro_relativo_anda_mas_nao_clica() {
    let mut pair = Pair::relative(Conditions::default());
    let click = Held::Button(1);
    let mouse = [
        Seen::Held(click, Phase::Down),
        Seen::Held(click, Phase::Up),
        Seen::Scroll(0, 120, ScrollUnit::Notch120),
    ];
    let keys = [down(A), up(A)];
    for (sight, clicks) in [
        (Sight::Free, true),
        (Sight::Frozen, false),
        (Sight::Free, true),
    ] {
        pair.a.order(Order::Sight(sight));
        pair.run(5 * MS);
        let before = pair.b.desk.cursor();
        pair.a.desk.motion(10 * 256, 0);
        pair.a.desk.hold(click, Phase::Down);
        pair.a.desk.hold(click, Phase::Up);
        pair.a.desk.act(Action::Scroll(1));
        pair.a.desk.tap(A);
        pair.run(50 * MS);
        let mut expected = if clicks { mouse.to_vec() } else { Vec::new() };
        expected.extend(keys);
        assert_eq!(pair.b.desk.seen(), expected, "{sight:?}");
        assert_eq!(pair.b.desk.cursor().0 - before.0, 10 * 256, "{sight:?}");
    }
    assert!(pair.a.ended().is_none());
}

#[test]
fn video_negociado_na_via_confiavel() {
    let mut pair = Pair::relative(Conditions::default());
    let ask = Body::Video(VideoStep::Ask(Formats {
        h264: true,
        vp8: true,
    }));
    pair.a.order(Order::Say(ask));
    // Só mensagens de vídeo saem por este caminho.
    pair.a.order(Order::Say(Body::Sync { counter: 99 }));
    pair.a.desk.tap(A);
    pair.run(20 * MS);
    assert!(pair.b.heard.contains(&Event::Heard(ask)));
    assert_eq!(pair.b.desk.seen(), [down(A), up(A)]);
    assert!(pair.a.ended().is_none());
}

#[test]
fn processo_do_par_que_nunca_aparece() {
    let mut pair = Pair::new(Conditions::default());
    pair.to_a.lossy.set(Conditions {
        loss: 1.0,
        ..Conditions::default()
    });
    pair.to_a.reliable.set(Conditions {
        loss: 1.0,
        ..Conditions::default()
    });
    pair.run(9_900 * MS);
    assert!(pair.a.ended().is_none(), "abrir um diálogo pode demorar");
    pair.run(200 * MS);
    assert_eq!(pair.a.ended().map(|e| e.reason), Some(StopReason::Timeout));
}
