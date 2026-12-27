//! Duas conexões ligadas por uma rede simulada, em tempo virtual.
#![allow(dead_code)]

use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use kkvm_lab::{Conditions, Medium, Net};
use kkvm_media::Coded;
use kkvm_transport::{
    Datagram, Down, Fence, Link, LinkEvent, Path, SendError, Sent, Settings, Subnet,
};
use kkvm_wire::Lane;

pub const A: SocketAddr = SocketAddr::new(IpAddr::V4(std::net::Ipv4Addr::new(10, 0, 0, 1)), 50_000);
pub const B: SocketAddr = SocketAddr::new(IpAddr::V4(std::net::Ipv4Addr::new(10, 0, 0, 2)), 50_000);

pub fn lan(address: SocketAddr) -> Fence {
    Fence::Lan(vec![Subnet {
        address: address.ip(),
        prefix: 24,
    }])
}

pub fn settings(address: SocketAddr, fence: Fence) -> Settings {
    Settings {
        paths: vec![Path::Host(address)],
        fence,
        video: false,
    }
}

/// Um quadro com cara de VP8: o primeiro bit diz se ele depende do anterior. O resto identifica o quadro.
pub fn vp8(at: Instant, number: u32, key: bool, size: usize) -> Coded {
    let mut bytes = vec![u8::from(!key)];
    bytes.extend(number.to_be_bytes());
    bytes.resize(size.max(bytes.len()), number as u8);
    Coded {
        key,
        at,
        bytes: bytes.into(),
    }
}

/// O número de um quadro de [`vp8`].
pub fn number(frame: &Coded) -> u32 {
    u32::from_be_bytes(frame.bytes[1..5].try_into().expect("número"))
}

pub struct End {
    pub link: Link,
    pub log: Vec<(Duration, LinkEvent)>,
    /// Pacotes de imagem, e do controle dela, que saíram daqui.
    pub image_packets: u64,
    /// Bytes das três vias de dados que saíram daqui, já cifrados.
    pub data_bytes: u64,
}

/// Se é um pacote de imagem ou do controle dela. Quem escuta a rede separa os tipos pelo primeiro byte (RFC 7983).
fn is_image(bytes: &[u8]) -> bool {
    matches!(bytes.first(), Some(128..=191))
}

impl End {
    fn count_out(&mut self, bytes: &[u8]) {
        match is_image(bytes) {
            true => self.image_packets += 1,
            false => self.data_bytes += bytes.len() as u64,
        }
    }

    fn collect(&mut self, now: Duration) {
        while let Some(event) = self.link.event() {
            self.log.push((now, event));
        }
    }

    pub fn is_up(&self) -> bool {
        self.log.iter().any(|(_, e)| *e == LinkEvent::Up)
    }

    pub fn down(&self) -> Option<Down> {
        self.log.iter().find_map(|(_, e)| match e {
            LinkEvent::Down(why) => Some(*why),
            _ => None,
        })
    }

    /// Quadros recebidos até agora, e se cada um segue o anterior.
    pub fn images(&mut self) -> Vec<(Duration, Coded, bool)> {
        let images = self.timed_images().into_iter();
        images
            .map(|(at, _, frame, contiguous)| (at, frame, contiguous))
            .collect()
    }

    /// O mesmo, com o tempo de cada um na trilha.
    pub fn timed_images(&mut self) -> Vec<(Duration, u32, Coded, bool)> {
        let (images, rest) = std::mem::take(&mut self.log)
            .into_iter()
            .partition(|(_, e)| matches!(e, LinkEvent::Image { .. }));
        self.log = rest;
        let images: Vec<_> = images;
        let image = |(at, event)| match event {
            LinkEvent::Image {
                frame,
                time,
                contiguous,
            } => Some((at, time, frame, contiguous)),
            _ => None,
        };
        images.into_iter().filter_map(image).collect()
    }

    pub fn count(&self, event: &LinkEvent) -> usize {
        self.log.iter().filter(|(_, e)| e == event).count()
    }

    pub fn packets(&mut self) -> impl Iterator<Item = (Duration, Lane, Vec<u8>)> {
        let (packets, rest) = std::mem::take(&mut self.log)
            .into_iter()
            .partition(|(_, e)| matches!(e, LinkEvent::Packet(..)));
        self.log = rest;
        let packets: Vec<_> = packets;
        packets.into_iter().filter_map(|(at, e)| match e {
            LinkEvent::Packet(lane, bytes) => Some((at, lane, bytes)),
            _ => None,
        })
    }
}

pub struct Pair {
    /// O SCTP arma o primeiro temporizador com o relógio monotônico real.
    /// Cada par parte do seu próprio instante e avança em tempo virtual.
    pub origin: Instant,
    pub a: End,
    pub b: End,
    pub to_b: Net<Datagram>,
    pub to_a: Net<Datagram>,
    now: Duration,
    cut_to_b: bool,
    cut_to_a: bool,
    /// Datagramas que ainda passam em cada sentido antes de um se perder.
    lose_to_b: Option<usize>,
    lose_to_a: Option<usize>,
    last_from_a: Vec<u8>,
}

/// Se é a vez de este se perder.
fn is_lost(countdown: &mut Option<usize>) -> bool {
    let now = *countdown == Some(0);
    *countdown = countdown.and_then(|n| n.checked_sub(1));
    now
}

impl Pair {
    pub fn new(seed: u64, conditions: Conditions) -> Self {
        Self::build(seed, conditions, false, |offer| offer)
    }

    fn build(
        seed: u64,
        conditions: Conditions,
        video: bool,
        relay: impl Fn(String) -> String,
    ) -> Self {
        let now = Instant::now();
        let settings = |address| Settings {
            video,
            ..settings(address, lan(address))
        };
        let (offered, offer) = Link::offer(&settings(A), now).expect("proposta");
        assert!(!offer.contains("m=video"), "{offer}");
        let (b, answer) = Link::answer(&settings(B), &relay(offer), now).expect("resposta");
        assert!(!answer.contains("m=video"), "{answer}");
        let a = offered.accept(&answer, now).expect("aceita");
        let end = |link| End {
            link,
            log: Vec::new(),
            image_packets: 0,
            data_bytes: 0,
        };
        Self {
            origin: now,
            a: end(a),
            b: end(b),
            to_b: Net::new(seed, conditions),
            to_a: Net::new(seed ^ 0xB0B, conditions),
            now: Duration::ZERO,
            cut_to_b: false,
            cut_to_a: false,
            lose_to_b: None,
            lose_to_a: None,
            last_from_a: Vec::new(),
        }
    }

    /// Conecta em uma rede boa e só depois aplica as condições pedidas.
    pub fn connected(seed: u64, conditions: Conditions) -> Self {
        Self::new(seed, Conditions::default()).connect(conditions)
    }

    /// O mesmo, em uma conexão por onde a imagem da tela pode passar.
    pub fn with_video(seed: u64, conditions: Conditions) -> Self {
        Self::build(seed, Conditions::default(), true, |offer| offer).connect(conditions)
    }

    fn connect(self, conditions: Conditions) -> Self {
        let mut pair = self;
        pair.run_until(Duration::from_secs(5), |p| p.a.is_up() && p.b.is_up());
        assert!(pair.a.is_up() && pair.b.is_up(), "não conectou");
        pair.set(conditions);
        pair
    }

    /// Alguém no caminho troca o resumo do certificado de A.
    pub fn with_swapped_fingerprint(seed: u64) -> Self {
        Self::build(seed, Conditions::default(), false, |offer| {
            let at = offer.find("a=fingerprint:sha-256 ").expect("resumo") + 22;
            let digit = if &offer[at..=at] == "0" { "1" } else { "0" };
            format!("{}{digit}{}", &offer[..at], &offer[at + 1..])
        })
    }

    pub fn now(&self) -> Duration {
        self.now
    }

    pub fn instant(&self) -> Instant {
        self.origin + self.now
    }

    /// Muda a rede nos dois sentidos.
    pub fn set(&mut self, conditions: Conditions) {
        self.to_a.set(conditions);
        self.to_b.set(conditions);
    }

    /// Os dois sentidos passam a dividir a mesma vazão, como no Wi-Fi.
    pub fn share_air(&mut self) {
        let air = Medium::default();
        self.to_a.share(&air);
        self.to_b.share(&air);
    }

    pub fn cut(&mut self, to_a: bool, to_b: bool) {
        self.cut_to_a = to_a;
        self.cut_to_b = to_b;
    }

    /// Perde um único datagrama, depois de `n` que passam.
    pub fn lose(&mut self, to_a: bool, n: usize) {
        match to_a {
            true => self.lose_to_a = Some(n),
            false => self.lose_to_b = Some(n),
        }
    }

    /// Se o datagrama escolhido já se perdeu.
    pub fn has_lost(&self) -> bool {
        self.lose_to_a.is_none() && self.lose_to_b.is_none()
    }

    pub fn send_a(&mut self, lane: Lane, bytes: &[u8]) -> Result<Sent, SendError> {
        let sent = self.a.link.send(self.instant(), lane, bytes);
        self.flush();
        sent
    }

    pub fn send_b(&mut self, lane: Lane, bytes: &[u8]) -> Result<Sent, SendError> {
        let sent = self.b.link.send(self.instant(), lane, bytes);
        self.flush();
        sent
    }

    /// B envia um quadro. Devolve se cabe outro.
    pub fn show(&mut self, frame: &Coded) -> bool {
        let room = self.b.link.show(self.instant(), frame);
        self.flush();
        room
    }

    /// Faz algo com as pontas neste instante, e põe na rede o que resultar.
    pub fn act<R>(&mut self, act: impl FnOnce(&mut Link, &mut Link, Instant) -> R) -> R {
        let now = self.instant();
        let result = act(&mut self.a.link, &mut self.b.link, now);
        self.flush();
        result
    }

    /// Último datagrama que A enviou, como quem escuta a rede o veria.
    pub fn sniff_from_a(&mut self) -> Vec<u8> {
        self.send_a(Lane::Health, b"observado").expect("envia");
        self.last_from_a.clone()
    }

    fn flush(&mut self) {
        while let Some(d) = self.a.link.transmit() {
            assert_eq!((d.from, d.to), (A, B), "saiu da rede");
            self.last_from_a.clone_from(&d.bytes);
            self.a.count_out(&d.bytes);
            if !is_lost(&mut self.lose_to_b) && !self.cut_to_b {
                self.to_b.send(self.now, d.bytes.len(), d);
            }
        }
        while let Some(d) = self.b.link.transmit() {
            assert_eq!((d.from, d.to), (B, A), "saiu da rede");
            self.b.count_out(&d.bytes);
            if !is_lost(&mut self.lose_to_a) && !self.cut_to_a {
                self.to_a.send(self.now, d.bytes.len(), d);
            }
        }
        self.a.collect(self.now);
        self.b.collect(self.now);
    }

    /// Próximo instante em que algo acontece.
    fn next(&self) -> Option<Duration> {
        let timer = |link: &Link| {
            link.deadline()
                .map(|at| at.saturating_duration_since(self.origin))
        };
        [
            self.to_a.next_arrival(),
            self.to_b.next_arrival(),
            timer(&self.a.link),
            timer(&self.b.link),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Avança até `until`, processando tudo no caminho.
    pub fn run_to(&mut self, until: Duration) {
        while self.step(until) {}
    }

    pub fn run(&mut self, time: Duration) {
        self.run_to(self.now + time);
    }

    pub fn run_until(&mut self, limit: Duration, done: impl Fn(&Self) -> bool) {
        let limit = self.now + limit;
        while !done(self) && self.step(limit) {}
    }

    fn step(&mut self, until: Duration) -> bool {
        self.flush();
        let next = self.next().unwrap_or(until);
        if next > until {
            self.now = self.now.max(until);
            return false;
        }
        self.now = self.now.max(next);
        let now = self.instant();
        while let Some(d) = self.to_b.receive(self.now) {
            self.b.link.receive(now, d.to, d.from, &d.bytes);
        }
        while let Some(d) = self.to_a.receive(self.now) {
            self.a.link.receive(now, d.to, d.from, &d.bytes);
        }
        for end in [&mut self.a, &mut self.b] {
            if end.link.deadline().is_some_and(|at| at <= now) {
                end.link.tick(now);
            }
        }
        self.flush();
        // Encerradas as duas pontas e vazia a rede, não há mais o que esperar.
        if self.next().is_none() {
            self.now = self.now.max(until);
            return false;
        }
        true
    }
}
