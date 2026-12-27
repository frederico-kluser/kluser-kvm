//! Um dos dois computadores: um processo sem privilégio nenhum, com a rede do espaço em que nasceu.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use kkvm_lab::Samples;
use kkvm_net::{Interface, Kind, Reach, RelayAccess, Servers, Trouble, Wire};
use kkvm_transport::{LinkEvent, Sent};
use kkvm_wire::Lane;
use tokio::io::{AsyncBufReadExt, BufReader, Lines, Stdin};
use tokio::time::{MissedTickBehavior, interval};

use crate::talk::{Command, End, Event, Order, Traffic};

/// Uma mensagem por via a cada tanto, como quem digita e mexe o mouse.
const EVERY: Duration = Duration::from_millis(5);

/// Quanto esperar pelo que falta voltar.
const PATIENCE: Duration = Duration::from_secs(3);

pub fn run() -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let mut orders = BufReader::new(tokio::io::stdin()).lines();
    let done = runtime.block_on(live(&mut orders));
    // A leitura da entrada fica presa em uma thread. Ninguém espera por ela.
    runtime.shutdown_background();
    done
}

fn tell(event: &Event) {
    println!("{}", serde_json::to_string(event).expect("mensagem"));
}

/// A próxima ordem. `None` quando o laboratório acabou.
async fn hear<T: serde::de::DeserializeOwned>(
    orders: &mut Lines<BufReader<Stdin>>,
) -> Result<Option<T>, String> {
    match orders.next_line().await {
        Ok(Some(line)) => serde_json::from_str(&line)
            .map(Some)
            .map_err(|e| e.to_string()),
        _ => Ok(None),
    }
}

async fn live(orders: &mut Lines<BufReader<Stdin>>) -> Result<(), String> {
    tell(&Event::Ready);
    let Some(order) = hear::<Order>(orders).await? else {
        return Ok(());
    };
    let wire = match connect(order, orders).await {
        Ok(Some(wire)) => wire,
        Ok(None) => return Ok(()),
        Err(why) => {
            tell(&Event::Failed(why));
            // Fica vivo até o laboratório mandar parar, para nada mudar enquanto ele confere.
            while hear::<Command>(orders).await?.is_some() {}
            return Ok(());
        }
    };
    Talk::new(wire).run(orders).await
}

async fn connect(
    order: Order,
    orders: &mut Lines<BufReader<Stdin>>,
) -> Result<Option<Wire>, String> {
    // Aqui toda placa é virtual, e no programa elas ficariam de fora.
    let mut cards = Interface::list();
    for card in &mut cards {
        card.kind = Kind::Wired;
    }
    let servers = Servers {
        stun: order.stun,
        relay: order.relay.map(|r| RelayAccess {
            urls: r.urls,
            username: r.username,
            credential: r.credential,
            valid_for: Duration::from_secs(3_600),
            max_bits_per_second: 20_000_000,
            max_packets_per_second: 4_000,
            authorities: vec![r.authority],
        }),
    };
    let reach = match order.only_relay {
        true => Reach::RelayOnly,
        false => Reach::Any,
    };
    if let Some(offer) = order.offer {
        let answered = Wire::answer_online(&cards, &servers, reach, false, &offer).await;
        let (wire, description) = answered.map_err(|e| e.to_string())?;
        tell(&Event::Description(description));
        return Ok(Some(wire));
    }
    let offered = Wire::offer_online(&cards, &servers, reach, false).await;
    let (proposal, description) = offered.map_err(|e| e.to_string())?;
    tell(&Event::Description(description));
    match hear(orders).await? {
        Some(Command::Answer(answer)) => proposal
            .accept(&answer)
            .map(Some)
            .map_err(|e| e.to_string()),
        _ => Ok(None),
    }
}

/// A conexão em uso, e o que passou por ela.
struct Talk {
    wire: Wire,
    traffic: Traffic,
    trips: Samples,
    /// Quando saiu cada mensagem da via das teclas que ainda não voltou.
    waiting: BTreeMap<u32, Instant>,
    sending: bool,
    /// Desde quando se espera o que falta voltar.
    resting: Option<Instant>,
}

impl Talk {
    fn new(wire: Wire) -> Self {
        Self {
            wire,
            traffic: Traffic::default(),
            trips: Samples::default(),
            waiting: BTreeMap::new(),
            sending: false,
            resting: None,
        }
    }

    async fn run(mut self, orders: &mut Lines<BufReader<Stdin>>) -> Result<(), String> {
        let mut clock = interval(EVERY);
        clock.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                event = self.wire.next() => self.happened(event)?,
                _ = clock.tick() => self.turn(),
                order = hear(orders) => match order? {
                    Some(Command::Rest) => {
                        self.sending = false;
                        self.resting = Some(Instant::now());
                    }
                    Some(Command::Close) => self.wire.close(),
                    Some(Command::Answer(_)) => return Err("resposta fora de hora".into()),
                    None => return Ok(()),
                },
            }
        }
    }

    fn happened(&mut self, event: LinkEvent) -> Result<(), String> {
        match event {
            LinkEvent::Up => {
                self.sending = true;
                tell(&Event::Up);
            }
            LinkEvent::Packet(lane, mut bytes) => match bytes[..] {
                [b'?', ..] => {
                    bytes[0] = b'!';
                    let _ = self.wire.send(lane, &bytes);
                }
                [b'!', a, b, c, d, ..] => self.back(lane, u32::from_le_bytes([a, b, c, d]))?,
                _ => return Err("mensagem estranha".into()),
            },
            LinkEvent::Down(why) => {
                (self.sending, self.resting) = (false, None);
                let troubles = self.wire.troubles();
                tell(&Event::Down(End {
                    why: format!("{why:?}"),
                    stun: name(troubles.stun),
                    relay: name(troubles.relay),
                    moved: troubles.moved,
                    text: troubles.to_string(),
                }));
            }
            _ => {}
        }
        Ok(())
    }

    fn back(&mut self, lane: Lane, number: u32) -> Result<(), String> {
        self.traffic.back[lane as usize] += 1;
        if lane == Lane::Input {
            // Nada falta e nada sai de ordem.
            let first = self.waiting.pop_first();
            let (_, at) = first
                .filter(|(n, _)| *n == number)
                .ok_or("uma tecla voltou fora de ordem")?;
            self.trips.add(at.elapsed());
        }
        Ok(())
    }

    fn turn(&mut self) {
        if self.sending {
            for lane in Lane::ALL {
                let number = self.traffic.sent[lane as usize];
                let mut message = [0; 40];
                message[0] = b'?';
                message[1..5].copy_from_slice(&number.to_le_bytes());
                if lane == Lane::Input {
                    self.waiting.insert(number, Instant::now());
                }
                if let Ok(Sent::Queued) = self.wire.send(lane, &message) {
                    self.traffic.sent[lane as usize] += 1;
                }
            }
        }
        let over =
            |since: Instant| since.elapsed() > PATIENCE || self.traffic.sent == self.traffic.back;
        if self.resting.is_some_and(over) {
            self.resting = None;
            let trip = self.trips.summary();
            let troubles = self.wire.troubles();
            let kind = self.wire.route_kind();
            tell(&Event::Traffic(Traffic {
                kind: kind.map_or_else(String::new, |k| format!("{k:?}")),
                local: self.is_local(),
                stun: name(troubles.stun),
                relay: name(troubles.relay),
                trip: [trip.p50_us, trip.p95_us, trip.max_us],
                ..self.traffic.clone()
            }));
        }
    }

    fn is_local(&self) -> bool {
        let cards = Interface::list();
        let near = |ip| cards.iter().any(|c| c.towards(ip).is_some());
        let route = self.wire.route();
        route.is_some_and(|(from, to)| near(from.ip()) && near(to.ip()))
    }
}

fn name(trouble: Option<Trouble>) -> Option<String> {
    trouble.map(|t| format!("{t:?}"))
}
