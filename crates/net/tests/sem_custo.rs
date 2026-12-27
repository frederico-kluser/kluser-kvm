//! O que cada mensagem custa a mais por passar pelos soquetes, comparado com a pilha sozinha.
//!
//! Uma sessão local não pode pagar pelo que só existe na internet.

mod estacao;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::net::SocketAddr;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use estacao::{Station, access};
use kkvm_net::{Interface, Reach, RelayTransport, RouteKind, Servers, Wire};
use kkvm_transport::{Datagram, Fence, Link, LinkEvent, Path, Settings};
use kkvm_wire::Lane;
use tokio::time::timeout;

struct Counting;

thread_local! {
    static SPENT: Cell<Cost> = const { Cell::new((0, 0)) };
}

// SAFETY: repassa tudo ao alocador do sistema; a contagem não aloca.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = SPENT.try_with(|s| {
            let (count, bytes) = s.get();
            s.set((count + 1, bytes + layout.size()));
        });
        // SAFETY: mesmas garantias recebidas de quem chama.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: mesmas garantias recebidas de quem chama.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// Alocações e bytes pedidos.
type Cost = (usize, usize);

const ROUNDS: usize = 400;
const MESSAGE: [u8; 40] = [7; 40];

/// O que foi gasto nesta thread desde `before`.
fn since(before: Cost) -> Cost {
    let (count, bytes) = SPENT.get();
    (count - before.0, bytes - before.1)
}

/// O custo de enviar e o de receber, no quarto mais barato e no mais caro das voltas.
///
/// Só parte das mensagens é confirmada na hora, e por isso há dois patamares. As pontas ficam de fora: são as
/// voltas em que um prazo da pilha venceu.
#[derive(Debug, Default)]
struct Costs {
    send: Vec<Cost>,
    receive: Vec<Cost>,
}

impl Costs {
    fn typical(mut self) -> [Cost; 4] {
        self.send.sort_unstable();
        self.receive.sort_unstable();
        let at = |list: &[Cost], part| list[list.len() * part / 4];
        let (send, receive) = (&self.send, &self.receive);
        [at(send, 1), at(send, 3), at(receive, 1), at(receive, 3)]
    }
}

/// A pilha sem soquete nenhum.
fn bare() -> [Cost; 4] {
    let settings = |port| Settings {
        paths: vec![Path::Host(SocketAddr::from(([127, 0, 0, 1], port)))],
        fence: Fence::Loopback,
        video: false,
    };
    let now = Instant::now;
    let (offered, offer) = Link::offer(&settings(4_001), now()).expect("proposta");
    let (mut b, answer) = Link::answer(&settings(4_002), &offer, now()).expect("resposta");
    let mut a = offered.accept(&answer, now()).expect("aceita");

    // Leva o que há de um lado ao outro, até os dois se calarem.
    let settle = |a: &mut Link, b: &mut Link| {
        loop {
            for link in [&mut *a, &mut *b] {
                if link.deadline().is_some_and(|at| at <= now()) {
                    link.tick(now());
                }
            }
            let (one, two) = (a.transmit(), b.transmit());
            if one.is_none() && two.is_none() {
                return;
            }
            let give = |link: &mut Link, d: Datagram| link.receive(now(), d.to, d.from, &d.bytes);
            one.into_iter().for_each(|d| give(b, d));
            two.into_iter().for_each(|d| give(a, d));
        }
    };
    let (mut up, start) = (0, Instant::now());
    while up < 2 {
        assert!(start.elapsed() < Duration::from_secs(10), "não abriu");
        settle(&mut a, &mut b);
        for link in [&mut a, &mut b] {
            up += usize::from(link.event() == Some(LinkEvent::Up));
        }
        std::thread::sleep(Duration::from_millis(1));
    }

    let mut costs = Costs::default();
    for _ in 0..ROUNDS {
        settle(&mut a, &mut b);
        let before = SPENT.get();
        a.send(now(), Lane::Motion, &MESSAGE).expect("envia");
        let datagram = a.transmit().expect("datagrama");
        assert_eq!(a.transmit(), None);
        costs.send.push(since(before));

        let before = SPENT.get();
        b.receive(now(), datagram.to, datagram.from, &datagram.bytes);
        let event = b.event();
        costs.receive.push(since(before));
        assert!(matches!(event, Some(LinkEvent::Packet(..))), "{event:?}");
    }
    costs.typical()
}

async fn measure(a: &mut Wire, b: &mut Wire) -> [Cost; 4] {
    let up = async { tokio::join!(a.next(), b.next()) };
    let up = timeout(Duration::from_secs(10), up).await;
    assert_eq!(up, Ok((LinkEvent::Up, LinkEvent::Up)));
    let mut costs = Costs::default();
    for _ in 0..ROUNDS {
        // As confirmações da volta anterior.
        let _ = timeout(Duration::from_millis(1), a.next()).await;
        let before = SPENT.get();
        a.send(Lane::Motion, &MESSAGE).expect("envia");
        costs.send.push(since(before));

        let before = SPENT.get();
        let event = timeout(Duration::from_secs(5), b.next()).await;
        costs.receive.push(since(before));
        assert!(matches!(event, Ok(LinkEvent::Packet(..))), "{event:?}");
    }
    costs.typical()
}

#[tokio::test]
async fn os_soquetes_nao_alocam_nada() {
    let bare = bare();
    println!("pilha sozinha: {bare:?}");
    let within = |name: &str, costs: [Cost; 4]| {
        println!("{name}: {costs:?}");
        for (cost, most) in costs.iter().zip(&bare) {
            assert!(cost <= most, "{name}: {costs:?}, e a pilha {bare:?}");
        }
    };

    let here = Interface::loopback();
    let (proposal, offer) = Wire::offer(&here, false).expect("proposta");
    let (mut b, answer) = Wire::answer(&here, false, &offer).expect("resposta");
    let mut a = proposal.accept(&answer).expect("aceita");
    within("rede local", measure(&mut a, &mut b).await);

    let (mut a, mut b) = online(&Servers::default(), Reach::Any).await;
    within("internet, direta", measure(&mut a, &mut b).await);
    assert_eq!(a.route_kind(), Some(RouteKind::Direct));

    // O servidor fica em outra thread, para o que ele aloca não entrar na conta.
    let (tell, told) = mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        runtime.expect("tokio").block_on(async {
            let station = Station::udp().await;
            tell.send(station.url()).expect("ensaio");
            std::future::pending::<()>().await;
        });
    });
    let relay = Some(access([told.recv().expect("estação")]));
    let servers = Servers {
        stun: Vec::new(),
        relay,
    };
    let (mut a, mut b) = online(&servers, Reach::RelayOnly).await;
    within("internet, por relay UDP", measure(&mut a, &mut b).await);
    assert_eq!(a.route_kind(), Some(RouteKind::Relay(RelayTransport::Udp)));
}

async fn online(servers: &Servers, reach: Reach) -> (Wire, Wire) {
    let here = [Interface::loopback()];
    let offered = Wire::offer_online(&here, servers, reach, false).await;
    let (proposal, offer) = offered.expect("proposta");
    let answered = Wire::answer_online(&here, servers, reach, false, &offer).await;
    let (b, answer) = answered.expect("resposta");
    (proposal.accept(&answer).expect("aceita"), b)
}
