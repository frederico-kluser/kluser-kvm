//! As cenas, o que se espera de cada uma e a tabela do resultado.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::net::IpAddr;
use std::time::{Duration, Instant};

use kkvm_lab::Samples;

use crate::lab::Side;
use crate::network::{A, Block, HOMES, Nat, SERVER, SPARE, call, count, home, ip};
use crate::relay::{Authority, NAME, Server, log_tail};
use crate::talk::{Command, End, Event, Order, Relay, Traffic};

const UDP: &str = "turn:203.0.113.10:3478?transport=udp";
const TCP: &str = "turn:203.0.113.10:3478?transport=tcp";
const TLS: &str = "turns:relay.example.com:443?transport=tcp";
const ALL: [&str; 3] = [UDP, TCP, TLS];

const DIRECT: &str = "Direct";
const BY_UDP: &str = "Relay(Udp)";
const BY_TCP: &str = "Relay(Tcp)";
const BY_TLS: &str = "Relay(Tls)";

/// Quanto tempo a conexão trabalha em cada cena.
const WORK: Duration = Duration::from_millis(1_500);

/// Repetições de cada rota para medir o tempo.
const ROUNDS: usize = 5;

const SECOND: Duration = Duration::from_secs(1);

/// O que uma cena teve de diferente do esperado.
type Outcome<T = ()> = Result<T, String>;

struct Lab {
    authority: Authority,
    /// Uma linha por cena.
    table: String,
    failed: usize,
    routes: Vec<Route>,
}

/// Tempos de uma rota, em várias sessões.
#[derive(Default)]
struct Route {
    name: &'static str,
    gather: Samples,
    open: Samples,
    trips: Vec<[f64; 3]>,
}

pub fn run() -> Outcome {
    let mut lab = Lab {
        authority: Authority::new()?,
        table: String::new(),
        failed: 0,
        routes: Vec::new(),
    };
    lab.paths()?;
    lab.barriers()?;
    lab.privacy()?;
    lab.refusals()?;
    lab.losses()?;
    lab.timing()?;
    let report = lab.report()?;
    println!("\n{report}");
    if let Some(path) = std::env::var_os("KKVM_RELATORIO") {
        std::fs::write(path, &report).map_err(|e| e.to_string())?;
    }
    match lab.failed {
        0 => Ok(()),
        n => Err(format!("{n} cenas não terminaram como esperado")),
    }
}

/// Duas pontas que já trocaram descrições.
struct Session {
    sides: [Side; 2],
    descriptions: [String; 2],
    /// Quanto cada lado levou para juntar os caminhos.
    gathered: [Duration; 2],
    /// Quando a resposta foi entregue.
    start: Instant,
}

impl Session {
    /// Faz o papel do sinalizador entre dois computadores.
    fn start(spaces: [&str; 2], orders: [Order; 2]) -> Outcome<Self> {
        let [mut a, mut b] = [Side::start(spaces[0])?, Side::start(spaces[1])?];
        let [one, two] = orders;
        let describe = |side: &mut Side, order: &Order| {
            let start = Instant::now();
            side.tell(order)?;
            match side.next(5 * SECOND)? {
                (at, Event::Description(text)) => Ok((text, at - start)),
                (_, Event::Failed(why)) => Err(why),
                (_, other) => Err(format!("{other:?} em vez da descrição")),
            }
        };
        let (offer, first) = describe(&mut a, &one)?;
        let two = Order {
            offer: Some(offer.clone()),
            ..two
        };
        let (answer, second) = describe(&mut b, &two)?;
        let start = Instant::now();
        a.tell(&Command::Answer(answer.clone()))?;
        Ok(Self {
            sides: [a, b],
            descriptions: [offer, answer],
            gathered: [first, second],
            start,
        })
    }

    /// Espera os dois lados abrirem. Devolve quanto levou.
    fn open(&mut self) -> Outcome<Duration> {
        let mut last = self.start;
        for side in &mut self.sides {
            match side.next(12 * SECOND)? {
                (at, Event::Up) => last = last.max(at),
                (_, other) => return Err(format!("{other:?} em vez de abrir")),
            }
        }
        Ok(last - self.start)
    }

    /// Deixa as três vias trabalharem, e confere que tudo voltou.
    fn work(&mut self) -> Outcome<[Traffic; 2]> {
        std::thread::sleep(WORK);
        for side in &mut self.sides {
            side.tell(&Command::Rest)?;
        }
        let mut both = [Traffic::default(), Traffic::default()];
        for (side, traffic) in self.sides.iter_mut().zip(&mut both) {
            *traffic = match side.next(5 * SECOND)? {
                (_, Event::Traffic(traffic)) => traffic,
                (_, other) => return Err(format!("{other:?} em vez das contagens")),
            };
            let Traffic { sent, back, .. } = &*traffic;
            // A via das teclas não perde nada. As outras podem perder, e aqui não deveriam perder quase nada.
            let kept = sent[1..]
                .iter()
                .zip(&back[1..])
                .all(|(s, b)| b * 20 >= s * 19);
            if sent[0] < 100 || sent[0] != back[0] || !kept {
                return Err(format!("foram {sent:?} e voltaram {back:?}"));
            }
        }
        Ok(both)
    }

    /// Encerra por um lado, e confere que o outro soube.
    fn close(&mut self) -> Outcome {
        self.sides[0].tell(&Command::Close)?;
        for (side, expected) in self.sides.iter_mut().zip(["Local", "Remote"]) {
            let (_, end) = ended(side, 2 * SECOND)?;
            if end.why != expected {
                return Err(format!("terminou por {}, e não por {expected}", end.why));
            }
        }
        Ok(())
    }

    /// Uma sessão inteira por esta rota.
    fn through(&mut self, kind: &str) -> Outcome<[Traffic; 2]> {
        self.open()?;
        let traffic = self.work()?;
        for side in &traffic {
            if side.kind != kind {
                return Err(format!("passou por {}, e não por {kind}", side.kind));
            }
        }
        self.close()?;
        Ok(traffic)
    }
}

/// Espera a conexão de um lado terminar.
fn ended(side: &mut Side, limit: Duration) -> Outcome<(Instant, End)> {
    match side.next(limit)? {
        (at, Event::Down(end)) => Ok((at, end)),
        (_, other) => Err(format!("{other:?} em vez do fim")),
    }
}

/// Endereços escritos em uma descrição.
fn addresses(description: &str) -> BTreeSet<IpAddr> {
    let words = description.split([' ', '/', '\r', '\n', '=']);
    let found = words.filter_map(|w| w.parse::<IpAddr>().ok());
    found.filter(|ip| !ip.is_unspecified()).collect()
}

fn expect(what: &str, got: Option<&str>, expected: Option<&str>) -> Outcome {
    if got == expected {
        return Ok(());
    }
    Err(format!("{what}: {got:?}, e não {expected:?}"))
}

/// Por onde uma pessoa conecta: com o relay por estes endereços, ou sem ele.
fn order(relay: Option<Relay>) -> Order {
    Order {
        stun: vec![format!("stun:{SERVER}:3478")],
        relay,
        only_relay: false,
        offer: None,
    }
}

fn only(relay: Relay) -> Order {
    Order {
        only_relay: true,
        ..order(Some(relay))
    }
}

/// Os mesmos servidores para os dois lados.
fn both(order: Order) -> [Order; 2] {
    [order.clone(), order]
}

fn homes(nat: Nat, block: Block) -> Outcome {
    home("casa-a", nat, block)?;
    home("casa-b", nat, block)
}

const APART: [&str; 2] = ["a", "b"];
const TOGETHER: [&str; 2] = ["a", "c"];

impl Lab {
    fn scene(&mut self, name: &str, expected: &str, run: impl FnOnce(&Self) -> Outcome<String>) {
        let start = Instant::now();
        let (got, mark) = match run(self) {
            Ok(got) => (got, "ok"),
            Err(why) => {
                self.failed += 1;
                println!("--- servidor TURN\n{}\n---", log_tail());
                (why, "**falhou**")
            }
        };
        println!(
            "[{mark}] {name}: {got} ({:.1} s)",
            start.elapsed().as_secs_f64()
        );
        let _ = writeln!(self.table, "| {name} | {expected} | {got} | {mark} |");
    }

    fn server(&self, quota: u32) -> Outcome<Server> {
        Server::start(&self.authority, NAME, quota)
    }

    fn all(&self) -> Relay {
        self.authority.access(&ALL)
    }

    /// O melhor caminho que cada par de casas permite.
    fn paths(&mut self) -> Outcome {
        let _server = self.server(100)?;
        homes(Nat::Keeps, Block::Nothing)?;
        self.scene("dois NAT que preservam a porta", "direta", |lab| {
            let before = count("internet", "ip conta ida")?;
            let mut session = Session::start(APART, both(order(Some(lab.all()))))?;
            let seen = addresses(&session.descriptions[0]);
            let expected = [A, HOMES[0], SERVER].map(|ip| ip.parse().expect("endereço"));
            if seen != BTreeSet::from(expected) {
                return Err("a descrição não tem os três endereços esperados".into());
            }
            let [traffic, _] = session.through(DIRECT)?;
            let packets = count("internet", "ip conta ida")? - before;
            if packets < u64::from(traffic.sent[0]) {
                return Err(format!("só {packets} pacotes foram de uma casa à outra"));
            }
            Ok("direta".into())
        });
        self.scene("a mesma rede local", "direta, sem sair dela", |lab| {
            let before = count("chave", "bridge conta vizinhos")?;
            let mut session = Session::start(TOGETHER, both(order(Some(lab.all()))))?;
            let traffic = session.through(DIRECT)?;
            if !traffic.iter().all(|t| t.local) {
                return Err("o caminho saiu da rede local".into());
            }
            let packets = count("chave", "bridge conta vizinhos")? - before;
            if packets < u64::from(traffic[0].sent[0]) {
                return Err(format!("só {packets} pacotes entre os dois"));
            }
            Ok("direta, pelos endereços da rede local".into())
        });
        home("casa-b", Nat::Symmetric, Block::Nothing)?;
        self.scene("um NAT simétrico e outro não", "relay UDP", |lab| {
            let mut session = Session::start(APART, both(order(Some(lab.all()))))?;
            session.through(BY_UDP).map(|_| "relay UDP".into())
        });
        homes(Nat::Symmetric, Block::Nothing)?;
        self.scene("dois NAT simétricos", "relay UDP", |lab| {
            let mut session = Session::start(APART, both(order(Some(lab.all()))))?;
            session.through(BY_UDP).map(|_| "relay UDP".into())
        });
        Ok(())
    }

    /// O que passa por um firewall, e o que se diz quando nada passa.
    fn barriers(&mut self) -> Outcome {
        let _server = self.server(100)?;
        homes(Nat::Keeps, Block::Udp)?;
        self.scene("UDP barrado nas duas casas", "relay TCP", |lab| {
            let mut session = Session::start(APART, both(order(Some(lab.all()))))?;
            session.through(BY_TCP).map(|_| "relay TCP".into())
        });
        homes(Nat::Keeps, Block::AllButWeb)?;
        self.scene("só a porta 443 aberta", "relay TLS", |lab| {
            let mut session = Session::start(APART, both(order(Some(lab.all()))))?;
            session.through(BY_TLS).map(|_| "relay TLS".into())
        });
        home("casa-a", Nat::Symmetric, Block::Nothing)?;
        self.scene(
            "um lado barrado e o outro não",
            "TLS de um lado, UDP do outro",
            |lab| {
                let mut session = Session::start(APART, both(order(Some(lab.all()))))?;
                session.open()?;
                let [a, b] = session.work()?;
                expect("de quem pode tudo", Some(&a.kind), Some(BY_UDP))?;
                expect("de quem só tem a 443", Some(&b.kind), Some(BY_TLS))?;
                session.close()?;
                Ok("TLS de um lado, UDP do outro".into())
            },
        );
        homes(Nat::Keeps, Block::Everything)?;
        for (name, relay, reason) in [
            ("tudo barrado, sem relay", None, "Absent"),
            ("tudo barrado, com relay", Some(self.all()), "Silent"),
        ] {
            self.scene(name, "falha informada no prazo", |_| {
                let mut session = Session::start(APART, both(order(relay)))?;
                let mut text = String::new();
                for side in &mut session.sides {
                    let (at, end) = ended(side, 12 * SECOND)?;
                    expect("fim", Some(&end.why), Some("PathLost"))?;
                    expect("relay", end.relay.as_deref(), Some(reason))?;
                    expect("STUN", end.stun.as_deref(), Some("Silent"))?;
                    if at - session.start > 11 * SECOND {
                        return Err("demorou demais".into());
                    }
                    text = end.text;
                }
                Ok(format!("“{text}”"))
            });
        }
        Ok(())
    }

    /// O modo só relay.
    fn privacy(&mut self) -> Outcome {
        let _server = self.server(100)?;
        homes(Nat::Keeps, Block::Nothing)?;
        let hidden = |session: &Session| {
            let only = BTreeSet::from([SERVER.parse::<IpAddr>().expect("endereço")]);
            let mut descriptions = session.descriptions.iter();
            match descriptions.all(|d| addresses(d) == only) {
                true => Ok(()),
                false => Err("uma descrição tem mais do que o endereço reservado".to_owned()),
            }
        };
        for (name, spaces, counters) in [
            (
                "só relay, na mesma rede local",
                TOGETHER,
                &[("chave", "bridge conta vizinhos")][..],
            ),
            (
                "só relay, entre duas casas",
                APART,
                &[("internet", "ip conta ida"), ("internet", "ip conta volta")],
            ),
        ] {
            self.scene(name, "relay, e nenhum pacote entre os dois", |lab| {
                let total = || -> Outcome<u64> {
                    let mut counters = counters.iter();
                    counters.try_fold(0, |sum, (space, name)| Ok(sum + count(space, name)?))
                };
                let before = total()?;
                let mut session = Session::start(spaces, both(only(lab.all())))?;
                hidden(&session)?;
                session.through(BY_UDP)?;
                match total()? - before {
                    0 => Ok("relay UDP, zero pacotes entre os dois".into()),
                    n => Err(format!("{n} pacotes entre os dois")),
                }
            });
        }
        for (name, url, kind) in [
            ("só relay, por TCP", TCP, BY_TCP),
            ("só relay, por TLS", TLS, BY_TLS),
        ] {
            self.scene(name, "relay", |lab| {
                let mut session = Session::start(APART, both(only(lab.authority.access(&[url]))))?;
                hidden(&session)?;
                session.through(kind).map(|_| kind.to_owned())
            });
        }
        self.scene("só um dos lados pede só relay", "relay nos dois", |lab| {
            let mut session = Session::start(TOGETHER, [order(Some(lab.all())), only(lab.all())])?;
            let traffic = session.through(BY_UDP)?;
            match traffic.iter().any(|t| t.local) {
                true => Err("há um caminho local".into()),
                false => Ok("relay nos dois".into()),
            }
        });
        Ok(())
    }

    /// Um relay que não ajuda não atrapalha o caminho direto, e o motivo chega à pessoa.
    fn refusals(&mut self) -> Outcome {
        let server = self.server(100)?;
        homes(Nat::Keeps, Block::Nothing)?;
        let wrong = |lab: &Self| Relay {
            credential: "outra".into(),
            ..lab.all()
        };
        let direct = |relay: Relay, reasons: [Option<&str>; 2]| -> Outcome {
            let mut session = Session::start(APART, both(order(Some(relay))))?;
            let traffic = session.through(DIRECT)?;
            for (side, reason) in traffic.iter().zip(reasons) {
                expect("relay", side.relay.as_deref(), reason)?;
            }
            Ok(())
        };
        self.scene("credencial errada", "direta, e o motivo guardado", |lab| {
            direct(wrong(lab), [Some("Credential"); 2])?;
            Ok("direta, motivo: credencial".into())
        });
        self.scene(
            "credencial errada, só relay",
            "recusa com o motivo",
            |lab| match Session::start(APART, both(only(wrong(lab)))) {
                Ok(_) => Err("aceitou a credencial".into()),
                Err(why) if why.contains("credencial") => Ok(format!("“{why}”")),
                Err(why) => Err(why),
            },
        );
        drop(server);

        let server = self.server(1)?;
        self.scene(
            "cota de uma reserva",
            "direta, e o motivo guardado",
            |lab| {
                direct(lab.all(), [None, Some("Quota")])?;
                Ok("direta, motivo no segundo lado: cota".into())
            },
        );
        homes(Nat::Symmetric, Block::Nothing)?;
        self.scene(
            "cota de uma reserva, com NAT simétrico",
            "relay com uma reserva só",
            |lab| {
                let mut session = Session::start(APART, both(order(Some(lab.all()))))?;
                let [_, b] = session.through(BY_UDP)?;
                expect("relay", b.relay.as_deref(), Some("Quota"))?;
                Ok("relay UDP, pela reserva do outro lado".into())
            },
        );
        drop(server);

        let _server = Server::start(&self.authority, "outro.example.com", 100)?;
        homes(Nat::Keeps, Block::Nothing)?;
        self.scene(
            "certificado de outro nome",
            "direta, e o motivo guardado",
            |lab| {
                direct(lab.authority.access(&[TLS]), [Some("Certificate"); 2])?;
                Ok("direta, motivo: certificado".into())
            },
        );
        self.scene(
            "certificado de outro nome, só relay",
            "recusa com o motivo",
            |lab| match Session::start(APART, both(only(lab.authority.access(&[TLS])))) {
                Ok(_) => Err("aceitou o certificado".into()),
                Err(why) if why.contains("certificado") => Ok(format!("“{why}”")),
                Err(why) => Err(why),
            },
        );
        Ok(())
    }

    /// O que acontece quando algo cai no meio.
    fn losses(&mut self) -> Outcome {
        homes(Nat::Symmetric, Block::Nothing)?;
        for (name, urls, crash, limit) in [
            ("servidor TURN morre, por UDP", &[UDP][..], true, 6 * SECOND),
            ("servidor TURN morre, por TCP", &[TCP], true, SECOND),
            ("servidor TURN some da rede", &[UDP], false, 6 * SECOND),
        ] {
            let mut server = self.server(100)?;
            self.scene(name, "termina e informa o motivo", |lab| {
                let mut session =
                    Session::start(APART, both(order(Some(lab.authority.access(urls)))))?;
                session.open()?;
                std::thread::sleep(WORK);
                let start = Instant::now();
                match crash {
                    true => server.kill(),
                    false => ip("-n servidor link set fora down")?,
                }
                let mut last = start;
                for side in &mut session.sides {
                    let (at, end) = ended(side, limit)?;
                    expect("fim", Some(&end.why), Some("PathLost"))?;
                    expect("relay", end.relay.as_deref(), Some("Lost"))?;
                    last = last.max(at);
                }
                Ok(format!("os dois lados terminaram em {}", ms(last - start)))
            });
            if !crash {
                ip("-n servidor link set fora up
                    -n servidor route add default via 203.0.113.1")?;
            }
        }

        let _server = self.server(100)?;
        homes(Nat::Keeps, Block::Nothing)?;
        // O cabo sai e volta, ou a rede dá outro endereço e depois o mesmo de antes.
        let route = "-n a route add default via 192.168.1.1";
        let changes = [
            (
                "a placa cai e volta, em caminho direto",
                false,
                "-n a link set placa down".to_owned(),
                format!("-n a link set placa up\n{route}"),
            ),
            (
                "a placa cai e volta, por relay",
                true,
                "-n a link set placa down".to_owned(),
                format!("-n a link set placa up\n{route}"),
            ),
            (
                "o endereço muda",
                false,
                format!(
                    "-n a addr del {A}/24 dev placa\n-n a addr add {SPARE}/24 dev placa\n{route}"
                ),
                format!(
                    "-n a addr del {SPARE}/24 dev placa\n-n a addr add {A}/24 dev placa\n{route}"
                ),
            ),
        ];
        for (name, relayed, change, undo) in changes {
            self.scene(name, "termina em até 1 s, e nada volta", |lab| {
                let order = match relayed {
                    true => only(lab.all()),
                    false => order(Some(lab.all())),
                };
                let mut session = Session::start(APART, both(order))?;
                session.open()?;
                std::thread::sleep(WORK);
                let start = Instant::now();
                ip(&change)?;
                let [a, b] = &mut session.sides;
                let (at, end) = ended(a, 2 * SECOND)?;
                expect("fim", Some(&end.why), Some("PathLost"))?;
                if !end.moved {
                    return Err("o motivo não é a mudança da rede".into());
                }
                let time = at - start;
                if time > SECOND {
                    return Err(format!("levou {}", ms(time)));
                }
                // O outro lado nota pela falta de resposta. A rede volta, e a conexão não.
                let (_, other) = ended(b, 5 * SECOND)?;
                ip(&undo)?;
                let before = count("internet", "ip conta ida")?;
                let quiet = a.is_quiet(3 * SECOND) && b.is_quiet(SECOND / 10);
                let packets = count("internet", "ip conta ida")? - before;
                if !quiet || packets > 0 {
                    return Err(format!("algo voltou: {packets} pacotes"));
                }
                Ok(format!(
                    "terminou em {}; no outro lado, {}",
                    ms(time),
                    other.why
                ))
            });
            // A cena seguinte precisa da rede inteira, mesmo que esta tenha parado no meio.
            let _ = ip(&undo);
        }
        Ok(())
    }

    /// Várias sessões por rota. A cota é a de uma sessão: se uma reserva ficasse para trás, a seguinte falharia.
    fn timing(&mut self) -> Outcome {
        let _server = self.server(2)?;
        homes(Nat::Keeps, Block::Nothing)?;
        for (name, spaces, relay, kind) in [
            ("direta, na mesma rede local", TOGETHER, None, DIRECT),
            ("direta, entre dois NAT", APART, None, DIRECT),
            ("relay por UDP", APART, Some(UDP), BY_UDP),
            ("relay por TCP", APART, Some(TCP), BY_TCP),
            ("relay por TLS", APART, Some(TLS), BY_TLS),
        ] {
            let mut route = Route {
                name,
                ..Route::default()
            };
            let title = format!("{ROUNDS} sessões seguidas, {name}");
            self.scene(
                &title,
                "todas abrem, e nenhuma reserva fica para trás",
                |lab| {
                    for _ in 0..ROUNDS {
                        let order = match relay {
                            Some(url) => only(lab.authority.access(&[url])),
                            None => order(Some(lab.all())),
                        };
                        let mut session = Session::start(spaces, both(order))?;
                        for time in session.gathered {
                            route.gather.add(time);
                        }
                        route.open.add(session.open()?);
                        let [traffic, other] = session.work()?;
                        for side in [&traffic, &other] {
                            expect("rota", Some(&side.kind), Some(kind))?;
                            expect("relay", side.relay.as_deref(), None)?;
                        }
                        route.trips.push(traffic.trip);
                        session.close()?;
                        // O servidor solta uma reserva um instante depois de confirmar.
                        std::thread::sleep(SECOND);
                    }
                    Ok("todas abriram".into())
                },
            );
            self.routes.push(route);
        }
        Ok(())
    }

    fn report(&self) -> Outcome<String> {
        let version = |program: &str, argument: &str| {
            let text = call(program, &[argument], "").unwrap_or_default();
            text.lines().next().unwrap_or("?").trim().to_owned()
        };
        let mut text = format!(
            "Linux {}, coturn {}, {}. Um só computador: os tempos não têm a distância de uma rede de \
            verdade.\n\n| Cena | Esperado | Obtido | |\n|---|---|---|---|\n{}\n",
            version("uname", "-r"),
            version("turnserver", "--version"),
            version("nft", "--version"),
            self.table
        );
        text.push_str(
            "| Rota | Sessões | Juntar os caminhos | Abrir | Ida e volta p50 | p95 | máx. |\n\
            |---|---:|---:|---:|---:|---:|---:|\n",
        );
        for route in &self.routes {
            let worst = |at: usize| route.trips.iter().map(|t| t[at]).fold(0.0, f64::max) / 1e3;
            let mut middle: Vec<_> = route.trips.iter().map(|t| t[0] / 1e3).collect();
            middle.sort_by(f64::total_cmp);
            let _ = writeln!(
                text,
                "| {} | {} | {:.0} ms | {:.0} ms | {:.2} ms | {:.2} ms | {:.2} ms |",
                route.name,
                route.trips.len(),
                route.gather.summary().p50_us / 1e3,
                route.open.summary().p50_us / 1e3,
                middle.get(middle.len() / 2).copied().unwrap_or_default(),
                worst(1),
                worst(2),
            );
        }
        text.push_str(
            "\nJuntar e abrir são medianas. O percentil 95 e o máximo da ida e volta são os da pior sessão.\n",
        );
        Ok(text)
    }
}

fn ms(time: Duration) -> String {
    format!("{} ms", time.as_millis())
}
