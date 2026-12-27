//! Compara a entrega confiável do SCTP com a desta ligação, em uma rede simulada que perde pacotes.
//!
//! cargo run --release -p kkvm-transport --example perda [minutos]
//!
//! Carga: digitação contínua e pulsos de 100 ms nos dois sentidos, como em uma sessão. Mede do envio à
//! entrega, em tempo virtual.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use kkvm_lab::{Action, Conditions, Load, Net, Profile, Samples};
use kkvm_transport::{Fence, Link, LinkEvent, Path, Settings};
use kkvm_wire::Lane;
use str0m::channel::{ChannelConfig, ChannelId, Reliability};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};

const MS: Duration = Duration::from_millis(1);

/// Uma ponta: quem envia e recebe nas vias de entrada e de saúde.
trait End {
    fn send(&mut self, now: Instant, input: bool, bytes: &[u8]);
    fn receive(&mut self, now: Instant, from: SocketAddr, at: SocketAddr, bytes: &[u8]);
    fn tick(&mut self, now: Instant);
    /// Datagramas a enviar, mensagens de entrada recebidas e próximo prazo.
    fn poll(&mut self) -> (Vec<Vec<u8>>, Vec<Vec<u8>>, Option<Instant>);
    fn is_up(&self) -> bool;
}

struct Ours(Link, bool);

impl End for Ours {
    fn send(&mut self, now: Instant, input: bool, bytes: &[u8]) {
        let lane = if input { Lane::Input } else { Lane::Health };
        let _ = self.0.send(now, lane, bytes);
    }
    fn receive(&mut self, now: Instant, from: SocketAddr, at: SocketAddr, bytes: &[u8]) {
        self.0.receive(now, at, from, bytes);
    }
    fn tick(&mut self, now: Instant) {
        self.0.tick(now);
    }
    fn poll(&mut self) -> (Vec<Vec<u8>>, Vec<Vec<u8>>, Option<Instant>) {
        let mut got = Vec::new();
        while let Some(event) = self.0.event() {
            match event {
                LinkEvent::Up => self.1 = true,
                LinkEvent::Packet(Lane::Input, bytes) => got.push(bytes),
                LinkEvent::Packet(..) => {}
                LinkEvent::Down(_) => self.1 = false,
            }
        }
        let out = std::iter::from_fn(|| self.0.transmit().map(|d| d.bytes)).collect();
        (out, got, self.0.deadline())
    }
    fn is_up(&self) -> bool {
        self.1
    }
}

/// A pilha sem nada nosso: via de entrada confiável e em ordem, via de saúde sem retransmissão.
struct Plain {
    rtc: Rtc,
    lanes: [ChannelId; 2],
    open: usize,
}

fn lanes() -> [ChannelConfig; 2] {
    [
        ChannelConfig {
            label: "input".into(),
            negotiated: Some(0),
            ..ChannelConfig::default()
        },
        ChannelConfig {
            label: "health".into(),
            negotiated: Some(1),
            ordered: false,
            reliability: Reliability::MaxRetransmits { retransmits: 0 },
            ..ChannelConfig::default()
        },
    ]
}

impl End for Plain {
    fn send(&mut self, now: Instant, input: bool, bytes: &[u8]) {
        self.tick(now);
        if let Some(mut channel) = self.rtc.channel(self.lanes[usize::from(!input)]) {
            let _ = channel.write(true, bytes);
        }
    }
    fn receive(&mut self, now: Instant, from: SocketAddr, at: SocketAddr, bytes: &[u8]) {
        if let Ok(r) = Receive::new(Protocol::Udp, from, at, bytes) {
            self.rtc
                .handle_input(Input::Receive(now, r))
                .expect("entrada");
        }
    }
    fn tick(&mut self, now: Instant) {
        self.rtc.handle_input(Input::Timeout(now)).expect("tempo");
    }
    fn poll(&mut self) -> (Vec<Vec<u8>>, Vec<Vec<u8>>, Option<Instant>) {
        let (mut out, mut got) = (Vec::new(), Vec::new());
        loop {
            match self.rtc.poll_output().expect("saída") {
                Output::Timeout(at) => return (out, got, Some(at)),
                Output::Transmit(t) => out.push(t.contents.into()),
                Output::Event(Event::ChannelOpen(..)) => self.open += 1,
                Output::Event(Event::ChannelData(d)) if d.id == self.lanes[0] => got.push(d.data),
                Output::Event(_) => {}
            }
        }
    }
    fn is_up(&self) -> bool {
        self.open == 2
    }
}

fn addresses() -> (SocketAddr, SocketAddr) {
    (
        "10.0.0.1:50000".parse().expect("endereço"),
        "10.0.0.2:50000".parse().expect("endereço"),
    )
}

fn ours(now: Instant) -> (Ours, Ours) {
    let (a, b) = addresses();
    let settings = |address| Settings {
        paths: vec![Path::Host(address)],
        fence: Fence::Open,
        video: false,
    };
    let (offered, offer) = Link::offer(&settings(a), now).expect("proposta");
    let (link_b, answer) = Link::answer(&settings(b), &offer, now).expect("resposta");
    let link_a = offered.accept(&answer, now).expect("aceita");
    (Ours(link_a, false), Ours(link_b, false))
}

fn plain(now: Instant) -> (Plain, Plain) {
    let (a, b) = addresses();
    let build = |address| {
        let mut rtc = Rtc::builder()
            .set_crypto_provider(Arc::new(str0m::crypto::from_feature_flags()))
            .set_dtls_version(str0m::config::DtlsVersion::Dtls13)
            .build(now);
        rtc.add_local_candidate(Candidate::host(address, Protocol::Udp).expect("candidato"));
        rtc
    };
    let (mut rtc_a, mut rtc_b) = (build(a), build(b));
    let mut api = rtc_a.sdp_api();
    let lanes_a = lanes().map(|c| api.add_channel_with_config(c));
    let (offer, pending) = api.apply().expect("há mudanças");
    let answer = rtc_b.sdp_api().accept_offer(offer).expect("resposta");
    let lanes_b = lanes().map(|c| rtc_b.direct_api().create_data_channel(c));
    rtc_a
        .sdp_api()
        .accept_answer(pending, answer)
        .expect("aceita");
    let end = |rtc, lanes| Plain {
        rtc,
        lanes,
        open: 0,
    };
    (end(rtc_a, lanes_a), end(rtc_b, lanes_b))
}

struct Outcome {
    delivery: Samples,
    sent: usize,
    bytes: u64,
    fell: bool,
}

fn measure(
    mut a: impl End,
    mut b: impl End,
    base: Instant,
    conditions: Conditions,
    time: Duration,
) -> Outcome {
    let (at_a, at_b) = addresses();
    let good = Conditions::default();
    let (mut to_b, mut to_a) = (Net::new(1, good), Net::new(2, good));
    let mut now = Duration::ZERO;
    let mut load = Load::new(Profile::Typing, 3).peekable();
    let (mut begun, mut next_pulse) = (None, Duration::ZERO);
    let mut sent_at: Vec<Duration> = Vec::new();
    let mut delivery = Samples::default();
    let mut bytes = 0;
    loop {
        let (out_a, _, wake_a) = a.poll();
        let (out_b, got_b, wake_b) = b.poll();
        for bytes in got_b {
            let index = u32::from_le_bytes(bytes[..4].try_into().expect("quatro bytes"));
            assert_eq!(index as usize, delivery.len(), "fora de ordem");
            delivery.add(now - sent_at[index as usize]);
        }
        for d in out_a {
            bytes += d.len() as u64 + 28;
            to_b.send(now, d.len(), d);
        }
        for d in out_b {
            bytes += d.len() as u64 + 28;
            to_a.send(now, d.len(), d);
        }
        if begun.is_none() && a.is_up() && b.is_up() {
            begun = Some(now);
            next_pulse = now;
            to_a.set(conditions);
            to_b.set(conditions);
        }
        let fell = begun.is_some() && !(a.is_up() && b.is_up());
        if fell || begun.is_some_and(|b| now > b + time) || now > time + MS * 10_000 {
            return Outcome {
                delivery,
                sent: sent_at.len(),
                bytes,
                fell,
            };
        }
        let mut next = [to_a.next_arrival(), to_b.next_arrival()]
            .into_iter()
            .flatten()
            .chain(
                [wake_a, wake_b]
                    .into_iter()
                    .flatten()
                    .map(|w| w.saturating_duration_since(base)),
            )
            .min()
            .unwrap_or(now + MS);
        if let Some(begun) = begun {
            next = next.min(next_pulse);
            if let Some((at, _)) = load.peek() {
                next = next.min(begun + *at);
            }
        }
        now = now.max(next);
        let instant = base + now;
        while let Some(d) = to_b.receive(now) {
            b.receive(instant, at_a, at_b, &d);
        }
        while let Some(d) = to_a.receive(now) {
            a.receive(instant, at_b, at_a, &d);
        }
        a.tick(instant);
        b.tick(instant);
        if let Some(begun) = begun {
            if now >= next_pulse {
                next_pulse += MS * 100;
                a.send(instant, false, &[0; 40]);
                b.send(instant, false, &[0; 40]);
            }
            while load.peek().is_some_and(|(at, _)| begun + *at <= now) {
                if let Some((_, Action::Key(..))) = load.next() {
                    // Tamanho de uma transição do protocolo, com o número dela no começo.
                    let mut message = [0; 38];
                    message[..4].copy_from_slice(&(sent_at.len() as u32).to_le_bytes());
                    a.send(instant, true, &message);
                    sent_at.push(now);
                }
            }
        }
    }
}

fn main() {
    let minutes: u64 = std::env::args()
        .nth(1)
        .and_then(|m| m.parse().ok())
        .unwrap_or(10);
    let time = Duration::from_secs(minutes * 60);
    println!("digitação por {minutes} min em cada linha, tempo virtual\n");
    println!(
        "| ida e volta | perda | entrega | transições | p50 | p95 | p99 | máximo | > 500 ms | kB/s |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|");
    for (delay, jitter) in [(MS / 2, Duration::ZERO), (MS * 20, MS * 10)] {
        for loss in [0.0, 0.01, 0.03, 0.10] {
            let conditions = Conditions {
                delay,
                jitter,
                loss,
                ..Conditions::default()
            };
            let base = Instant::now();
            let (a, b) = plain(base);
            let sctp = measure(a, b, base, conditions, time);
            let (a, b) = ours(base);
            let own = measure(a, b, base, conditions, time);
            for (name, o) in [("SCTP", sctp), ("ligação", own)] {
                let s = o.delivery.summary();
                println!(
                    "| {:.0} ms | {:.0}% | {name}{} | {} | {:.1} ms | {:.1} ms | {:.1} ms | {:.1} ms | {} | {:.1} |",
                    (delay * 2 + jitter).as_secs_f64() * 1e3,
                    loss * 100.0,
                    if o.fell { " (caiu)" } else { "" },
                    o.sent,
                    s.p50_us / 1e3,
                    s.p95_us / 1e3,
                    s.p99_us / 1e3,
                    s.max_us / 1e3,
                    o.delivery.above(MS * 500),
                    o.bytes as f64 / time.as_secs_f64() / 1e3,
                );
            }
        }
    }
}
