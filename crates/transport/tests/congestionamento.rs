//! V07: quando a rede encolhe, a imagem cede a vez ao teclado e ao mouse, e volta sem ficar subindo e descendo.
//!
//! Tudo em tempo virtual, então a carga da máquina não muda os números. A conexão, a política, a numeração da
//! entrada e os pulsos são os do programa. São simulados a rede, a tela, o codificador e o decodificador.

mod comum;

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::io::Write as _;
use std::time::Duration;

use comum::{Pair, number, start, vp8};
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
    most: 20_000_000,
};
/// O motor confere a imagem, e o processo de entrada conta o atraso, nesta cadência.
const TICK: u128 = 100;
/// Vazão em cada fase, em Mbit/s, e a duração dela.
const PHASES: [(u64, u32); 4] = [(20, 20), (4, 20), (1, 20), (20, 40)];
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
    screen: Screen,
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
    fn new(screen: Screen, seed: u64) -> Self {
        Self {
            screen,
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
            Choice::Pause => {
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
        let frame = vp8(start() + at, self.count, key, self.size(quality, key));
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
    frames: usize,
    /// Do começo ao fim dela.
    worst: Samples,
    lost: u64,
    /// Quando a escolha mudou de cadência ou de tamanho, contado do começo da fase.
    changes: Vec<(Duration, Choice)>,
    choice: Choice,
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
    /// Quem assiste perdeu um quadro, e quando pediu outro pela última vez.
    broken: bool,
    asked: Duration,
    budget: u32,
    ended: Option<String>,
}

impl Rig {
    fn new(case: &Case, screen: Screen) -> Self {
        let mut pair = Pair::with_video(case.seed, case.conditions(PHASES[0].0));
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
            source: Source::new(screen, case.seed ^ 0xB),
            policy: Adaptation::default(),
            broken: false,
            asked: Duration::ZERO,
            budget: 0,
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
    fn run(&mut self, case: &Case, (mbps, seconds): (u64, u32)) -> Stretch {
        let begin = self.pair.now();
        self.pair.set(case.conditions(mbps));
        let lost = |pair: &Pair| pair.to_a.lost + pair.to_b.lost;
        let before = lost(&self.pair);
        let mut all = Stretch {
            mbps,
            motion: Samples::default(),
            keys: Samples::default(),
            ages: Samples::default(),
            frames: 0,
            worst: Samples::default(),
            lost: 0,
            changes: Vec::new(),
            choice: self.policy.choice(),
            ended: None,
        };
        let end = begin + SECOND * seconds;
        while self.pair.now() < end && self.ended.is_none() {
            self.pair.run(MS);
            let steady = self.pair.now() >= end - STEADY;
            self.hear(&mut all, steady);
            self.control();
            self.receive(&mut all, begin);
            let t = (self.pair.now() - begin).as_millis();
            if std::env::var_os("KKVM_TRACO").is_some() && t.is_multiple_of(20) && t <= 2_000 && self.is_showing() && begin > SECOND * 10 {
                println!(
                    "{mbps}\t{t}\tfila {:.0}\tida {:.0}\torçamento {}\ttaxa {}\tpacotes {}\tperdidos {}\trepetidos {}/{}\trtt {:?}",
                    self.pair.to_a.backlog(self.pair.now()).as_secs_f64() * 1e3,
                    self.pair.to_b.backlog(self.pair.now()).as_secs_f64() * 1e3,
                    self.budget / 1_000,
                    match self.policy.choice() { Choice::Show(q) => q.bitrate / 1_000, Choice::Pause => 0 },
                    self.pair.b.image_packets,
                    self.pair.to_a.lost,
                    self.pair.a.link.counters().repeated,
                    self.pair.b.link.counters().repeated,
                    self.b.health.rtt().map(|d| d.as_millis()),
                );
            }
        }
        all.lost = lost(&self.pair) - before;
        all.choice = self.policy.choice();
        let ended = self.ended.clone();
        all.ended = ended.map(|why| (self.pair.now() - begin, why));
        all
    }

    /// O que chegou às duas pontas.
    fn hear(&mut self, all: &mut Stretch, steady: bool) {
        let (mut motion, mut keys, mut ages) =
            (Samples::default(), Samples::default(), Samples::default());
        let packets: Vec<_> = self.pair.b.packets().collect();
        for (at, _, bytes) in packets {
            let packet = Packet::decode(&bytes).expect("pacote");
            let result = match packet.body {
                Body::Pulse(pulse) => {
                    self.b.health.on_pulse(at, &pulse);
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
        }
        let news = std::mem::take(&mut self.pair.b.log);
        for (at, event) in news {
            let at = start() + at;
            match event {
                LinkEvent::Room => {
                    self.source.room = true;
                    self.policy.left(at);
                }
                LinkEvent::Budget(bits) => {
                    self.budget = bits;
                    self.policy.budget(bits);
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
            let at = start() + now;
            if let Some(rtt) = self.b.health.rtt() {
                self.policy.delay(at, rtt);
            }
            let before = shape(self.policy.choice());
            if let Some(choice) = self.policy.decide(at) {
                self.source.choose(choice);
                if shape(choice) != before {
                    all.changes.push((now - begin, choice));
                }
            }
        }
        if let Some(frame) = self.source.turn(now) {
            self.policy.leaves(frame.at);
            self.source.room = self.pair.show(&frame);
            if self.source.room {
                self.policy.left(start() + now);
            }
        }
    }
}

/// Cadência e tamanho, sem a taxa, que muda o tempo todo.
fn shape(choice: Choice) -> Option<(u32, u32)> {
    match choice {
        Choice::Show(quality) => Some((quality.pixels, quality.rate)),
        Choice::Pause => None,
    }
}

fn name(choice: Choice) -> String {
    match shape(choice) {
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
    /// Os dois sentidos dividem a mesma vazão.
    shared: bool,
    screen: Screen,
}

impl Case {
    fn conditions(&self, mbps: u64) -> Conditions {
        Conditions {
            delay: self.delay,
            jitter: self.jitter,
            loss: self.loss,
            bandwidth: Some(mbps * 1_000_000),
            queue: 200 * MS,
            ..Conditions::default()
        }
    }

    /// Todas as fases, com a imagem e sem ela.
    fn rehearse(&self) -> [Vec<Stretch>; 2] {
        let result = [self.screen, Screen::Off].map(|screen| {
            let mut rig = Rig::new(self, screen);
            PHASES.map(|phase| rig.run(self, phase)).into()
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

    fn table(&self, [with, without]: &[Vec<Stretch>; 2]) -> String {
        let mut text = format!("### {}\n\n", self.name);
        text += "| Vazão | Imagem no fim | Última mudança | Mudanças | Quadros/s | Idade da imagem | Movimento | \
                 Movimento sem imagem | Teclas | Teclas sem imagem | Pior movimento | Pacotes perdidos |\n";
        text += "|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|\n";
        let p95 = |samples: &Samples| match samples.is_empty() {
            true => "—".into(),
            false => format!("{:.1} ms", samples.summary().p95_us / 1e3),
        };
        for (with, without) in with.iter().zip(without) {
            let last = with.changes.last();
            let last = last.map_or("—".into(), |(at, _)| format!("{:.1} s", at.as_secs_f64()));
            let _ = writeln!(
                text,
                "| {} Mbit/s | {} | {last} | {} | {:.0} | {} | {} | {} | {} | {} | {:.0} ms | {} |",
                with.mbps,
                name(with.choice),
                with.changes.len(),
                with.frames as f64 / STEADY.as_secs_f64(),
                p95(&with.ages),
                p95(&with.motion),
                p95(&without.motion),
                p95(&with.keys),
                p95(&without.keys),
                with.worst.summary().max_us / 1e3,
                with.lost,
            );
        }
        for stretch in with {
            let steps = stretch.changes.iter();
            let steps: Vec<_> = steps
                .map(|(at, choice)| format!("{} em {:.1} s", name(*choice), at.as_secs_f64()))
                .collect();
            let _ = writeln!(text, "\n{} Mbit/s: {}", stretch.mbps, steps.join(", "));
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

#[test]
fn em_um_cabo_ou_na_internet() {
    Case {
        name: "Cada sentido com a sua vazão",
        seed: 1,
        delay: 10 * MS,
        jitter: 2 * MS,
        loss: 0.0,
        shared: false,
        screen: Screen::Moving,
    }
    .rehearse();
}

#[test]
fn no_wifi_os_dois_sentidos_dividem_o_ar() {
    Case {
        name: "Os dois sentidos dividem a vazão",
        seed: 2,
        delay: 2 * MS,
        jitter: 2 * MS,
        loss: 0.0,
        shared: true,
        screen: Screen::Moving,
    }
    .rehearse();
}

#[test]
fn com_perda() {
    Case {
        name: "Com 1% de perda",
        seed: 3,
        delay: 20 * MS,
        jitter: 10 * MS,
        loss: 0.01,
        shared: false,
        screen: Screen::Moving,
    }
    .rehearse();
}

#[test]
fn com_a_tela_parada() {
    Case {
        name: "Tela parada",
        seed: 4,
        delay: 10 * MS,
        jitter: 2 * MS,
        loss: 0.0,
        shared: false,
        screen: Screen::Still,
    }
    .rehearse();
}
