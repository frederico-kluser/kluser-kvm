//! W05: caminhos por um relay, e o modo em que nenhum outro existe.

use std::collections::BTreeSet;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use kkvm_transport::{Down, Fence, Link, LinkError, LinkEvent, Path, Settings};

const MS: Duration = Duration::from_millis(1);

fn at(text: &str) -> SocketAddr {
    text.parse().expect("endereço")
}

/// O que uma ponta oferece: o soquete, como ele é visto de fora e a reserva no relay.
struct Place {
    host: SocketAddr,
    public: SocketAddr,
    relayed: SocketAddr,
}

fn places() -> (Place, Place) {
    let place = |host, public, relayed| Place {
        host: at(host),
        public: at(public),
        relayed: at(relayed),
    };
    (
        place("10.1.0.2:50001", "198.51.100.1:50001", "203.0.113.5:49201"),
        place("10.2.0.2:50002", "198.51.100.2:50002", "203.0.113.5:49202"),
    )
}

impl Place {
    fn relay(&self) -> Path {
        Path::Relay {
            relayed: self.relayed,
            local: self.host,
        }
    }

    fn anywhere(&self) -> Settings {
        let reflexive = Path::Reflexive {
            public: self.public,
            base: self.host,
        };
        Settings {
            paths: vec![Path::Host(self.host), reflexive, self.relay()],
            fence: Fence::Open,
            video: false,
        }
    }

    fn relay_only(&self) -> Settings {
        Settings {
            paths: vec![self.relay()],
            fence: Fence::Relayed(Box::new(Fence::Open)),
            video: false,
        }
    }
}

fn connect(a: &Settings, b: &Settings) -> Result<(Link, Link), LinkError> {
    let now = Instant::now();
    let (offered, offer) = Link::offer(a, now)?;
    let (b, answer) = Link::answer(b, &offer, now)?;
    Ok((offered.accept(&answer, now)?, b))
}

/// Entrega na hora o que for para um endereço do outro lado. Devolve por onde A mandou algo.
fn run(a: &mut Link, b: &mut Link, time: Duration) -> BTreeSet<(SocketAddr, SocketAddr)> {
    let mut used = BTreeSet::new();
    let steps = u32::try_from(time.as_millis()).expect("cabe");
    let origin = Instant::now();
    for step in 0..steps {
        let now = origin + MS * step;
        for link in [&mut *a, &mut *b] {
            if link.deadline().is_some_and(|at| at <= now) {
                link.tick(now);
            }
        }
        loop {
            let (from_a, from_b) = (a.transmit(), b.transmit());
            if from_a.is_none() && from_b.is_none() {
                break;
            }
            if let Some(d) = from_a {
                used.insert((d.from, d.to));
                b.receive(now, d.to, d.from, &d.bytes);
            }
            if let Some(d) = from_b {
                a.receive(now, d.to, d.from, &d.bytes);
            }
        }
    }
    used
}

fn events(link: &mut Link) -> Vec<LinkEvent> {
    std::iter::from_fn(|| link.event()).collect()
}

/// Todo endereço que aparece em um texto.
fn addresses(description: &str) -> BTreeSet<IpAddr> {
    let words = description.split([' ', '\r', '\n', '=']);
    words.filter_map(|w| w.parse().ok()).collect()
}

/// O par oferece todos os caminhos, e chega a tentar o direto. Quem só aceita relay não vê os outros
/// endereços, não responde ao que vem deles e não manda nem uma verificação para fora do relay.
#[test]
fn no_modo_so_relay_nada_vai_direto() {
    let (one, two) = places();
    let (mut a, mut b) = connect(&one.relay_only(), &two.anywhere()).expect("combinam");
    let peers: Vec<_> = a.peers().iter().map(|p| (p.address, p.relayed)).collect();
    assert_eq!(peers, [(two.relayed, true)]);

    let used = run(&mut a, &mut b, MS * 3_000);
    assert_eq!(used, BTreeSet::from([(one.relayed, two.relayed)]));
    assert_eq!(events(&mut a), [LinkEvent::Up]);
    assert_eq!(events(&mut b), [LinkEvent::Up]);
    assert_eq!(a.route(), Some((one.relayed, two.relayed)));
    assert!(a.is_relay(two.relayed) && !a.is_relay(two.host));
    assert!(
        a.counters().refused > 0,
        "o par nem tentou o caminho direto"
    );
}

#[test]
fn a_descricao_do_modo_so_relay_nao_tem_outro_endereco() {
    let (one, two) = places();
    let now = Instant::now();
    let (_, offer) = Link::offer(&one.relay_only(), now).expect("proposta");
    let (_, answer) = Link::answer(&two.relay_only(), &offer, now).expect("resposta");
    let nowhere = at("0.0.0.0:0").ip();
    for (text, place) in [(&offer, &one), (&answer, &two)] {
        assert_eq!(
            addresses(text),
            BTreeSet::from([nowhere, place.relayed.ip()])
        );
        let candidates = text.lines().filter(|l| l.starts_with("a=candidate:"));
        let kinds: Vec<_> = candidates.map(|l| l.contains(" typ relay ")).collect();
        assert_eq!(kinds, [true]);
    }
    // O mesmo exame acha os endereços quando eles existem.
    let (_, open) = Link::offer(&one.anywhere(), now).expect("proposta");
    assert!(addresses(&open).contains(&one.host.ip()));
}

#[test]
fn no_modo_so_relay_um_par_sem_relay_nao_serve() {
    let (one, two) = places();
    let mut bare = two.anywhere();
    bare.paths.pop();
    let refused = Some(LinkError::NoRemotePath);
    assert_eq!(connect(&one.relay_only(), &bare).err(), refused);
    assert_eq!(connect(&bare, &one.relay_only()).err(), refused);
}

/// Com caminho direto, ele é o escolhido, mesmo havendo relay dos dois lados.
#[test]
fn o_caminho_direto_vem_antes_do_relay() {
    let (one, two) = places();
    let (mut a, mut b) = connect(&one.anywhere(), &two.anywhere()).expect("combinam");
    run(&mut a, &mut b, MS * 3_000);
    let (from, to) = a.route().expect("há caminho");
    assert_eq!((from, to), (one.host, two.host));
    assert!(!a.is_relay(to));
}

#[test]
fn perder_o_caminho_encerra_na_hora_e_sem_despedida() {
    let (one, two) = places();
    let (mut a, mut b) = connect(&one.relay_only(), &two.relay_only()).expect("combinam");
    run(&mut a, &mut b, MS * 1_000);
    events(&mut a);
    a.abandon();
    a.abandon();
    assert_eq!(events(&mut a), [LinkEvent::Down(Down::PathLost)]);
    assert_eq!((a.transmit(), a.deadline()), (None, None));
}
