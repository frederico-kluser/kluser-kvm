//! V07: quando a rede encolhe, a imagem cede a vez ao teclado e ao mouse, e volta sem ficar subindo e descendo.
//!
//! Tudo em tempo virtual, então a carga da máquina não muda os números. A conexão, a política, a numeração da
//! entrada e os pulsos são os do programa. São simulados a rede, a tela, o codificador e o decodificador.

mod comum;
#[path = "congestionamento/perfis.rs"]
mod perfis;

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::io::Write as _;
use std::time::{Duration, Instant};

use comum::{Pair, number, vp8};
use kkvm_input_flow::{Edge, Inbound, InboundLimits, Outbound, SendPolicy};
use kkvm_lab::{Conditions, Rng, Samples};
use kkvm_media::{Adaptation, Choice, Coded, Format, Quality, STILL};
use kkvm_receiver::{Health, HealthConfig, PeerProgress};
use kkvm_transport::{LinkEvent, Pace};
use kkvm_wire::{Body, KeyUsage, Packet, Phase, PointerMode};

const MS: Duration = Duration::from_millis(1);
const SECOND: Duration = Duration::from_secs(1);
const GENERATION: u32 = 7;
/// O mesmo do motor.
const PACE: Pace = Pace {
    first: 8_000_000,
    most: 8_000_000,
};
/// O motor também confere a imagem nesta cadência, com ou sem medida nova.
const TICK: u128 = 100;
/// Vazão em cada fase, em Mbit/s, e a duração dela.
const PHASES: &[(u64, u32)] = &[(20, 20), (4, 20), (1, 20), (20, 40)];
/// Do fim de cada fase, com tudo já adaptado.
const STEADY: Duration = Duration::from_secs(8);

/// Tempo entre duas imagens de um monitor a 60 Hz.
const REFRESH: Duration = Duration::from_micros(16_667);
/// Tempo de comprimir um quadro.
const ENCODING: Duration = Duration::from_millis(8);

/// O que há na tela de quem mostra.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Screen {
    /// Ninguém a mostra.
    Off,
    /// Muda a cada quadro, como em um vídeo ou uma janela arrastada.
    Moving,
    /// Só é comprimida de novo de vez em quando.
    Still,
}

/// O processo de entrada de uma ponta: numeração, pulsos e provas de progresso.
struct Voice {
    flow: Outbound,
    health: Health,
    pulses: u32,
}

impl Voice {
    fn new(seed: u64, now: Duration) -> Self {
        Self {
            flow: Outbound::new(GENERATION, PointerMode::Absolute, SendPolicy::default()),
            health: Health::new(HealthConfig::default(), seed, now),
            pulses: 0,
        }
    }

    /// O que precisa sair agora.
    fn due(&mut self, now: Duration, applied: PeerProgress) -> Vec<Packet> {
        let mut out = Vec::new();
        if let Some(pulse) = self.health.pulse(now, applied) {
            self.pulses += 1;
            out.push(Packet {
                generation: GENERATION,
                seq: self.pulses,
                body: Body::Pulse(pulse),
            });
        }
        if self.health.sync_due(now) {
            out.push(self.flow.sync());
        }
        out
    }
}

/// Um acontecimento de quem controla, e quando.
type Sent = VecDeque<(u32, Duration)>;

/// Tira da fila o que já foi aplicado, e conta quanto demorou.
fn settle(sent: &mut Sent, applied: u32, at: Duration, into: &mut Samples) {
    while sent.front().is_some_and(|(seq, _)| *seq <= applied) {
        if let Some((_, since)) = sent.pop_front() {
            into.add(at - since);
        }
    }
}

/// A captura e o codificador, com as regras de [`kkvm_media::Outlet`]: duas vezes, e só se comprime o que tem vez.
struct Source {
    origin: Instant,
    screen: Screen,
    /// Atraso do codificador entre a captura e a entrega, além do tempo de compressão.
    lag: Duration,
    rng: Rng,
    /// `None` é a pausa.
    quality: Option<Quality>,
    key: bool,
    /// Vezes dadas cujo quadro ainda não foi para a conexão.
    out: usize,
    due: Duration,
    /// Captura da última imagem comprimida.
    last: Duration,
    encoding: Option<(Duration, Coded)>,
    ready: VecDeque<Coded>,
    room: bool,
    count: u32,
    /// Quando cada quadro foi capturado.
    captured: Vec<Duration>,
}

impl Source {
    fn new(screen: Screen, seed: u64, origin: Instant) -> Self {
        Self {
            origin,
            screen,
            lag: Duration::ZERO,
            rng: Rng::new(seed),
            quality: Some(Quality::FULL),
            key: true,
            out: 0,
            due: Duration::ZERO,
            last: Duration::ZERO,
            encoding: None,
            ready: VecDeque::new(),
            room: true,
            count: 0,
            captured: Vec::new(),
        }
    }

    fn choose(&mut self, choice: Choice) {
        self.quality = match choice {
            Choice::Show(quality) => Some(quality),
            Choice::Hold | Choice::Pause => {
                self.ready.clear();
                (self.encoding, self.out, self.key) = (None, 0, true);
                None
            }
        };
    }

    /// Anda até agora. Devolve o quadro que a conexão pode levar, se houver.
    fn turn(&mut self, now: Duration) -> Option<Coded> {
        if let Some((_, frame)) = self.encoding.take_if(|(done, _)| *done <= now) {
            self.ready.push_back(frame);
        }
        let sent = self.ready.pop_front_if(|_| self.room);
        self.out -= usize::from(sent.is_some());
        self.capture(now);
        sent
    }

    fn capture(&mut self, now: Duration) {
        let Some(quality) = self.quality.filter(|_| self.encoding.is_none()) else {
            return;
        };
        let due = self.due.max(now);
        if self.out == 2 || due - now > quality.interval() {
            return;
        }
        let refresh = now.as_nanos() / REFRESH.as_nanos();
        let at = match self.screen {
            Screen::Off => return,
            Screen::Moving => REFRESH * refresh as u32,
            Screen::Still if self.key || now >= self.last + STILL => now,
            Screen::Still => return,
        };
        if at <= self.last && self.count > 0 {
            return;
        }
        self.due = due + quality.interval();
        self.last = at;
        self.out += 1;
        self.count += 1;
        self.captured.push(at);
        let key = std::mem::take(&mut self.key);
        let frame = vp8(
            self.origin + at - self.lag,
            self.count,
            key,
            self.size(quality, key),
        );
        self.encoding = Some((now + ENCODING, frame));
    }

    /// Bytes de um quadro. O controle de taxa erra para os dois lados, e nem a pior imagem é de graça.
    fn size(&mut self, quality: Quality, key: bool) -> usize {
        let mean = f64::from(quality.bitrate) / f64::from(quality.rate) / 8.0;
        let noise = 0.6 + self.rng.below(800) as f64 / 1_000.0;
        let weight = match (key, self.screen) {
            (true, _) => 4.0,
            (false, Screen::Still) => 0.1,
            (false, _) => noise,
        };
        let least = f64::from(quality.pixels) * 0.02 / 8.0;
        (mean * weight).max(least) as usize
    }
}

/// O que aconteceu em uma fase.
struct Stretch {
    mbps: u64,
    /// No fim da fase, com tudo já adaptado.
    motion: Samples,
    keys: Samples,
    ages: Samples,
    round_trip: Samples,
    frames: usize,
    /// O maior tempo sem um quadro novo.
    freeze: Duration,
    /// Quanto quem chegasse à rede esperaria nela.
    queue: Samples,
    /// Do começo ao fim dela.
    worst: Samples,
    worst_key: Samples,
    worst_queue: Samples,
    lost: u64,
    /// Bytes das vias de dados, na ida e na volta.
    data: [u64; 2],
    /// Quando a imagem parou para a rede se esvaziar.
    holds: Vec<Duration>,
    /// Quando a escolha mudou de cadência ou de tamanho, contado do começo da fase.
    changes: Vec<(Duration, Shape)>,
    shape: Shape,
    /// O controle acabou, o que não pode acontecer: quando, e por quê.
    ended: Option<(Duration, String)>,
}

struct Rig {
    pair: Pair,
    a: Voice,
    b: Voice,
    inbound: Inbound,
    /// Movimentos ainda sem número, e os já enviados.
    fresh: Vec<Duration>,
    moves: Sent,
    keys: Sent,
    next_key: Duration,
    is_down: bool,
    rng: Rng,
    source: Source,
    policy: Adaptation,
    shape: Shape,
    /// Até quanto a conexão procura.
    goal: u32,
    /// A última ida e volta do teclado e do mouse.
    felt: Duration,
    /// Quando apareceu o último quadro.
    seen: Duration,
    /// Quem assiste perdeu um quadro, e quando pediu outro pela última vez.
    broken: bool,
    asked: Duration,
    ended: Option<String>,
}

impl Rig {
    fn new(case: &Case, screen: Screen) -> Self {
        let mut pair = Pair::with_video(case.seed, case.conditions(case.phases[0].0));
        if case.shared {
            pair.share_air();
        }
        if screen != Screen::Off {
            pair.act(|a, b, now| {
                a.watch(now, 1, Format::Vp8).expect("assiste");
                b.share(now, 1, Format::Vp8, PACE).expect("mostra");
            });
        }
        let now = pair.now();
        let mode = PointerMode::Absolute;
        Self {
            a: Voice::new(1 << 20, now),
            b: Voice::new(1 << 30, now),
            inbound: Inbound::new(GENERATION, mode, InboundLimits::default()),
            fresh: Vec::new(),
            moves: Sent::new(),
            keys: Sent::new(),
            next_key: now,
            is_down: false,
            rng: Rng::new(case.seed ^ 0xA),
            source: Source::new(screen, case.seed ^ 0xB, pair.origin),
            policy: Adaptation::default(),
            shape: shape(Quality::FULL),
            goal: PACE.most,
            felt: Duration::ZERO,
            seen: now,
            broken: false,
            asked: Duration::ZERO,
            ended: None,
            pair,
        }
    }

    fn end(&mut self, why: impl std::fmt::Debug) {
        self.ended.get_or_insert_with(|| format!("{why:?}"));
    }

    fn is_showing(&self) -> bool {
        self.source.screen != Screen::Off
    }

    /// Uma fase inteira, ou até o controle acabar.
    fn run(&mut self, case: &Case, phase: (u64, u32)) -> Stretch {
        self.sample(case, phase, STEADY)
    }

    fn sample(&mut self, case: &Case, (mbps, seconds): (u64, u32), window: Duration) -> Stretch {
        let begin = self.pair.now();
        self.pair.set(case.conditions(mbps));
        let lost = |pair: &Pair| pair.to_a.lost + pair.to_b.lost;
        let before = lost(&self.pair);
        let mut all = Stretch {
            mbps,
            motion: Samples::default(),
            keys: Samples::default(),
            ages: Samples::default(),
            round_trip: Samples::default(),
            frames: 0,
            freeze: Duration::ZERO,
            queue: Samples::default(),
            worst: Samples::default(),
            worst_key: Samples::default(),
            worst_queue: Samples::default(),
            lost: 0,
            data: [self.pair.a.data_bytes, self.pair.b.data_bytes],
            holds: Vec::new(),
            changes: Vec::new(),
            shape: self.shape,
            ended: None,
        };
        let end = begin + SECOND * seconds;
        while self.pair.now() < end && self.ended.is_none() {
            self.pair.run(MS);
            let steady = self.pair.now() >= end - window;
            self.hear(&mut all, steady, begin);
            self.control();
            self.receive(&mut all, begin);
            let now = self.pair.now();
            let queue = self.pair.to_a.backlog(now).max(self.pair.to_b.backlog(now));
            all.worst_queue.add(queue);
            if steady {
                all.queue.add(queue);
            }
        }
        all.lost = lost(&self.pair) - before;
        all.data[0] = self.pair.a.data_bytes - all.data[0];
        all.data[1] = self.pair.b.data_bytes - all.data[1];
        all.shape = self.shape;
        let ended = self.ended.clone();
        all.ended = ended.map(|why| (self.pair.now() - begin, why));
        all
    }

    /// O que chegou às duas pontas.
    fn hear(&mut self, all: &mut Stretch, steady: bool, begin: Duration) {
        let (mut motion, mut keys, mut ages) =
            (Samples::default(), Samples::default(), Samples::default());
        let packets: Vec<_> = self.pair.b.packets().collect();
        for (at, _, bytes) in packets {
            let packet = Packet::decode(&bytes).expect("pacote");
            let result = match packet.body {
                Body::Pulse(pulse) => {
                    self.b.health.on_pulse(at, &pulse);
                    let felt = self.b.health.rtt().unwrap_or_default();
                    if std::mem::replace(&mut self.felt, felt) != felt {
                        self.policy.delay(self.pair.origin + at, felt);
                    }
                    continue;
                }
                Body::MotionAbsolute { .. } => self.inbound.motion(at, &packet, &mut |_| {}),
                body => {
                    if let Body::Sync { counter } = body {
                        self.b.health.on_sync(at, counter);
                    }
                    self.inbound.input(&packet, &mut |_| {})
                }
            };
            if let Err(why) = result {
                self.end(why);
            }
            let applied = self.inbound.motion_applied();
            settle(&mut self.moves, applied, at, &mut motion);
            let applied = self.inbound.edge_applied();
            settle(&mut self.keys, applied, at, &mut keys);
        }
        let packets: Vec<_> = self.pair.a.packets().collect();
        for (at, _, bytes) in packets {
            match Packet::decode(&bytes).expect("pacote").body {
                Body::Pulse(pulse) => {
                    if let Some(progress) = self.a.health.on_pulse(at, &pulse) {
                        self.a.flow.confirm_motion(progress.motion);
                        if let Some(rtt) = self.a.health.rtt() {
                            self.a.flow.pace(at, rtt);
                            if steady {
                                all.round_trip.add(rtt);
                            }
                        }
                    }
                }
                Body::Sync { counter } => self.a.health.on_sync(at, counter),
                body => panic!("{body:?}"),
            }
        }
        for (at, frame, contiguous) in self.pair.a.images() {
            self.broken = !frame.key && (self.broken || !contiguous);
            if self.broken {
                if at >= self.asked + 250 * MS {
                    self.asked = at;
                    self.pair.act(|a, _, now| a.refresh(now));
                }
                continue;
            }
            ages.add(at - self.source.captured[number(&frame) as usize - 1]);
            all.freeze = all.freeze.max(at - std::mem::replace(&mut self.seen, at));
        }
        let news = std::mem::take(&mut self.pair.b.log);
        for (at, event) in news {
            let at = self.pair.origin + at;
            match event {
                LinkEvent::Room => {
                    self.source.room = true;
                    self.policy.left(at);
                }
                LinkEvent::Measure(measure) => {
                    self.policy.budget(measure.budget);
                    self.policy.loss(at, measure.loss);
                    if let Some(delay) = measure.delay {
                        self.policy.delay(at, delay);
                    }
                    self.adapt(all, begin);
                }
                LinkEvent::Refresh => {
                    self.source.key = true;
                    self.policy.refreshed(at);
                }
                LinkEvent::Up => {}
                event => self.end(event),
            }
        }
        if let Some(down) = self.pair.a.down() {
            self.end(down);
        }
        all.worst.extend(&motion);
        all.worst_key.extend(&keys);
        if steady {
            all.motion.extend(&motion);
            all.keys.extend(&keys);
            all.frames += ages.len();
            all.ages.extend(&ages);
        }
    }

    /// Quem controla: um mouse de 1000 Hz sem parar e uma tecla a cada quarenta milissegundos.
    fn control(&mut self) {
        let now = self.pair.now();
        if let Some(stall) = self.a.health.stalled(now) {
            self.end(("A", stall));
        }
        let x = (now.as_micros() as u32).wrapping_mul(1_000);
        self.a.flow.move_to(0, 0, x, !x);
        self.fresh.push(now);
        let mut out = Vec::new();
        if now >= self.next_key {
            self.next_key = now + Duration::from_millis(30 + self.rng.below(21));
            self.is_down = !self.is_down;
            let key = KeyUsage {
                page: KeyUsage::KEYBOARD_PAGE,
                usage: 4,
            };
            let phase = if self.is_down { Phase::Down } else { Phase::Up };
            let packet = self.a.flow.edge(Edge::Key { key, phase });
            self.keys.push_back((packet.seq, now));
            if let Body::Key { anchor, .. } = packet.body {
                self.number(anchor.motion_seq());
            }
            out.push(packet);
        }
        if let Some(packet) = self.a.flow.poll_motion(now) {
            self.number(packet.seq);
            out.push(packet);
        }
        let none = PeerProgress { edge: 0, motion: 0 };
        out.extend(self.a.due(now, none));
        for packet in out {
            let bytes = packet.encode().expect("pacote").to_vec();
            if let Err(why) = self.pair.send_a(packet.body.lane(), &bytes) {
                self.end(why);
            }
        }
    }

    /// Os movimentos desde a última amostra vão nesta.
    fn number(&mut self, seq: u32) {
        self.moves.extend(self.fresh.drain(..).map(|at| (seq, at)));
    }

    /// O motor refaz as contas da imagem.
    fn adapt(&mut self, all: &mut Stretch, begin: Duration) {
        let now = self.pair.now();
        let at = self.pair.instant();
        if let Some(choice) = self.policy.decide(at) {
            self.source.choose(choice);
            let shape = match choice {
                Choice::Show(quality) => shape(quality),
                Choice::Pause => None,
                Choice::Hold => {
                    all.holds.push(now - begin);
                    self.pair.act(|_, b, now| b.hold(now));
                    self.shape
                }
            };
            if self.shape != shape {
                self.shape = shape;
                all.changes.push((now - begin, shape));
            }
        }
        let most = self.policy.goal(at);
        if let Some(first) = self.policy.restart() {
            let pace = Pace { first, most };
            self.pair.act(|_, b, now| b.pace(now, pace));
        } else if self.goal != most {
            self.pair.act(|_, b, now| b.seek(now, most));
        }
        self.goal = most;
    }

    /// Quem recebe: responde aos pulsos, mede e mostra a tela.
    fn receive(&mut self, all: &mut Stretch, begin: Duration) {
        let now = self.pair.now();
        if let Err(why) = self.inbound.check(now) {
            self.end(why);
        }
        if let Some(stall) = self.b.health.stalled(now) {
            self.end(("B", stall));
        }
        let applied = PeerProgress {
            edge: self.inbound.edge_applied(),
            motion: self.inbound.motion_applied(),
        };
        for packet in self.b.due(now, applied) {
            let bytes = packet.encode().expect("pacote").to_vec();
            if let Err(why) = self.pair.send_b(packet.body.lane(), &bytes) {
                self.end(why);
            }
        }
        if !self.is_showing() {
            return;
        }
        if now.as_millis().is_multiple_of(TICK) {
            self.adapt(all, begin);
        }
        if let Some(frame) = self.source.turn(now) {
            self.policy.leaves(frame.at);
            self.source.room = self.pair.show(&frame);
            if self.source.room {
                self.policy.left(self.pair.instant());
            }
        }
    }
}

/// Cadência e tamanho, sem a taxa, que muda o tempo todo. Nada, se pausada.
type Shape = Option<(u32, u32)>;

fn shape(quality: Quality) -> Shape {
    Some((quality.pixels, quality.rate))
}

fn name(shape: Shape) -> String {
    match shape {
        None => "pausada".into(),
        Some((pixels, rate)) => {
            let height = (f64::from(pixels) * 9.0 / 16.0).sqrt().round();
            format!("{height}p{rate}")
        }
    }
}

struct Case {
    name: &'static str,
    seed: u64,
    delay: Duration,
    jitter: Duration,
    loss: f64,
    /// Quanto a rede guarda antes de descartar.
    queue: Duration,
    /// Os dois sentidos dividem a mesma vazão.
    shared: bool,
    screen: Screen,
    phases: &'static [(u64, u32)],
}

/// Um cabo ou uma internet boa, sem perdas.
const CABLE: Case = Case {
    name: "Cada sentido com a sua vazão",
    seed: 1,
    delay: Duration::from_millis(10),
    jitter: Duration::from_millis(2),
    loss: 0.0,
    queue: Duration::from_millis(200),
    shared: false,
    screen: Screen::Moving,
    phases: PHASES,
};

impl Case {
    fn conditions(&self, mbps: u64) -> Conditions {
        Conditions {
            delay: self.delay,
            jitter: self.jitter,
            loss: self.loss,
            bandwidth: Some(mbps * 1_000_000),
            queue: self.queue,
            ..Conditions::default()
        }
    }

    /// Todas as fases, com a imagem e sem ela.
    fn rehearse(&self) -> [Vec<Stretch>; 2] {
        let result = [self.screen, Screen::Off].map(|screen| {
            let mut rig = Rig::new(self, screen);
            self.phases.iter().map(|p| rig.run(self, *p)).collect()
        });
        let table = self.table(&result);
        println!("{table}");
        if let Some(path) = std::env::var_os("KKVM_RELATORIO") {
            let mut options = std::fs::OpenOptions::new();
            let file = options.create(true).append(true).open(path);
            let written = file.and_then(|mut file| file.write_all(table.as_bytes()));
            written.expect("relatório");
        }
        for stretch in result.iter().flatten() {
            assert_eq!(stretch.ended, None, "{} Mbit/s", stretch.mbps);
        }
        result
    }

    /// O mesmo, conferindo como a imagem termina cada fase.
    fn ends(&self, expected: &[&[&str]]) -> [f64; 2] {
        let mut increase = [0.0_f64; 2];
        assert_eq!(expected.len(), self.phases.len());
        let [with, without] = self.rehearse();
        let p95 = |samples: &Samples| samples.summary().p95_us / 1e3;
        for ((with, without), expected) in with.iter().zip(&without).zip(expected) {
            let (which, shape) = (with.mbps, name(with.shape));
            assert!(expected.contains(&shape.as_str()), "{which}: {shape}");
            // Uma imagem que fica subindo e descendo cansa mais do que uma pior.
            assert!(with.changes.len() <= 9, "{which}: {:?}", with.changes);
            assert!(with.holds.len() <= 6, "{which}: {:?}", with.holds);
            let inputs = [(&with.motion, &without.motion), (&with.keys, &without.keys)];
            for (worst, (with, without)) in increase.iter_mut().zip(inputs) {
                assert!(
                    !with.is_empty() && !without.is_empty(),
                    "{which}: faltam amostras"
                );
                let (with, without) = (p95(with), p95(without));
                *worst = worst.max(with - without);
                assert!(
                    with <= without + 30.0,
                    "{which}: {with} ms, e sem imagem {without} ms"
                );
            }
        }
        increase
    }

    fn table(&self, [with, without]: &[Vec<Stretch>; 2]) -> String {
        let mut text = format!("### {}\n\n", self.name);
        text += "| Vazão | Imagem no fim | Última mudança | Mudanças | Freadas | Quadros/s | Idade da imagem | \
                 Fila da rede | Movimento | Movimento sem imagem | Teclas | Teclas sem imagem | Pior fila | \
                 Pior movimento | Pior tecla | Imagem congelada | Pacotes perdidos | Dados | Dados sem imagem |\n";
        text += "|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|\n";
        let p95 = |samples: &Samples| match samples.is_empty() {
            true => "—".into(),
            false => format!("{:.1} ms", samples.summary().p95_us / 1e3),
        };
        for ((with, without), (_, seconds)) in with.iter().zip(without).zip(self.phases) {
            let rate = |data: [u64; 2]| {
                let [there, back] = data.map(|n| n * 8 / 1_000 / u64::from(*seconds));
                format!("{there} + {back} kbit/s")
            };
            let last = with.changes.last();
            let last = last.map_or("—".into(), |(at, _)| format!("{:.1} s", at.as_secs_f64()));
            let _ = writeln!(
                text,
                "| {} Mbit/s | {} | {last} | {} | {} | {:.0} | {} | {} | {} | {} | {} | {} | {:.0} ms | \
                 {:.0} ms | {:.0} ms | {:.0} ms | {} | {} | {} |",
                with.mbps,
                name(with.shape),
                with.changes.len(),
                with.holds.len(),
                with.frames as f64 / STEADY.as_secs_f64(),
                p95(&with.ages),
                p95(&with.queue),
                p95(&with.motion),
                p95(&without.motion),
                p95(&with.keys),
                p95(&without.keys),
                with.worst_queue.summary().max_us / 1e3,
                with.worst.summary().max_us / 1e3,
                with.worst_key.summary().max_us / 1e3,
                with.freeze.as_secs_f64() * 1e3,
                with.lost,
                rate(with.data),
                rate(without.data),
            );
        }
        for stretch in with {
            let steps = stretch.changes.iter();
            let steps = steps.map(|(at, shape)| (*at, name(*shape)));
            let holds = stretch.holds.iter().map(|at| (*at, "freada".into()));
            let mut all: Vec<(Duration, String)> = steps.chain(holds).collect();
            all.sort();
            let all: Vec<_> = all
                .iter()
                .map(|(at, what)| format!("{what} em {:.2} s", at.as_secs_f64()))
                .collect();
            if all.is_empty() {
                let _ = writeln!(text, "\n{} Mbit/s sem mudanças.", stretch.mbps);
            } else {
                let _ = writeln!(text, "\n{} Mbit/s — {}", stretch.mbps, all.join(", "));
            }
        }
        for (which, stretches) in [("Com", with), ("Sem", without)] {
            for stretch in stretches {
                if let Some((at, why)) = &stretch.ended {
                    let at = at.as_secs_f64();
                    let _ = writeln!(
                        text,
                        "\n**{which} imagem, a {} Mbit/s, o controle acabou em {at:.1} s: {why}**",
                        stretch.mbps
                    );
                }
            }
        }
        text + "\n"
    }
}

const FULL: &str = "1080p60";
const HALF: &str = "1080p30";
const SMALL: &str = "900p30";
const LEAST: &str = "720p30";
const PAUSED: &str = "pausada";

#[test]
fn em_um_cabo_ou_na_internet() {
    CABLE.ends(&[&[FULL], &[HALF, SMALL], &[LEAST], &[FULL]]);
}

fn wifi(seed: u64, name: &'static str) -> [f64; 2] {
    let case = Case {
        name,
        seed,
        delay: 2 * MS,
        shared: true,
        ..CABLE
    };
    // A 1 Mbit/s, o teclado e o mouse já ocupam um terço, e o resto não basta para a menor imagem em movimento.
    case.ends(&[&[FULL], &[HALF, SMALL], &[LEAST, PAUSED], &[FULL]])
}

#[test]
fn no_wifi_os_dois_sentidos_dividem_o_ar() {
    wifi(2, "Os dois sentidos dividem a vazão");
}

#[test]
fn a_entrada_continua_quando_a_fila_do_wifi_satura() {
    // A 1 Mbit/s a confirmação da entrada se perdia após 2,4 s (108),
    // o p95 das teclas piorava mais de 30 ms (222) ou a sessão caía
    // enquanto a fila ainda diminuía depois da freada (300).
    wifi(108, "Wi-Fi com a fila saturada");
    wifi(222, "Wi-Fi com atraso nas teclas");
    wifi(300, "Wi-Fi com escoamento demorado");
}

#[test]
#[ignore = "360 pares de sessões de 100 s em relógio virtual"]
fn saturacao_no_wifi() {
    let mut worst = [0.0_f64; 2];
    for seed in 1..=360 {
        println!("Semente {seed}");
        for (peak, increase) in worst.iter_mut().zip(wifi(seed, "Wi-Fi compartilhado")) {
            *peak = peak.max(increase);
        }
    }
    let [motion, keys] = worst;
    println!("Maior aumento de p95, movimento {motion:.3} ms e teclas {keys:.3} ms");
}

#[test]
fn com_perda() {
    for (seed, loss, name) in [(3, 0.01, "Com 1% de perda"), (5, 0.03, "Com 3% de perda")] {
        let case = Case {
            name,
            seed,
            loss,
            delay: 20 * MS,
            jitter: 10 * MS,
            ..CABLE
        };
        case.ends(&[
            &[FULL, HALF],
            &[HALF, SMALL],
            &[LEAST, PAUSED],
            &[FULL, HALF],
        ]);
    }
}

#[test]
fn com_uma_fila_curta() {
    let case = Case {
        name: "Fila de 30 ms",
        seed: 6,
        queue: 30 * MS,
        ..CABLE
    };
    case.ends(&[&[FULL], &[HALF, SMALL], &[LEAST, PAUSED], &[FULL, HALF]]);
}

#[test]
fn a_imagem_comeca_em_uma_rede_ruim() {
    let case = Case {
        name: "Começo a 2 Mbit/s",
        seed: 7,
        phases: &[(2, 20), (20, 30)],
        ..CABLE
    };
    case.ends(&[&[SMALL, LEAST], &[FULL]]);
}

#[test]
fn com_a_tela_parada() {
    let case = Case {
        name: "Tela parada",
        seed: 4,
        screen: Screen::Still,
        ..CABLE
    };
    case.ends(&[&[FULL], &[HALF, SMALL], &[LEAST], &[FULL]]);
}

/// O mesmo atraso introduzido no teste do motor, mas com a capacidade do caminho conhecida.
/// Uma máquina de CI ocupada não consegue garantir essa vazão no próprio loopback.
#[test]
fn o_codificador_que_se_recupera_volta_a_1080p60_em_ate_vinte_segundos() {
    let mut rig = Rig::new(&CABLE, Screen::Moving);
    let mut phase = |lag, seconds| {
        rig.source.lag = lag;
        let result = rig.run(&CABLE, (20, seconds));
        assert_eq!(result.ended, None);
        assert!(!result.keys.is_empty() && !result.motion.is_empty());
        result
    };
    assert_eq!(name(phase(Duration::ZERO, 8).shape), FULL);
    assert_eq!(name(phase(300 * MS, 8).shape), LEAST);
    let stalled = phase(800 * MS, 8);
    assert!(stalled.changes.iter().any(|(_, s)| s.is_none()));
    let recovered = phase(Duration::ZERO, 20);
    assert_eq!(name(recovered.shape), FULL, "{:?}", recovered.changes);
    assert!(recovered.frames >= 30 * STEADY.as_secs() as usize);
}
