//! O que uma conexão pela internet tem a mais do que uma local: a procura de caminhos, o relay, os prazos e
//! a vigia das placas.

use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use kkvm_transport::{Datagram, Fence, Link, LinkEvent, Path, Settings};
use tokio::task::{JoinHandle, spawn_blocking};

use crate::relay::{self, Gone, Relay};
use crate::wire::Sockets;
use crate::{
    Interface, Kind, Reach, RelayTransport, RouteKind, Servers, Trouble, Troubles, WireError, stun,
};

/// Prazo para juntar todos os caminhos. O que não respondeu fica de fora.
const GATHER: Duration = Duration::from_secs(3);

/// Prazo para um deles funcionar, depois que os dois lados se conhecem.
const OPEN: Duration = Duration::from_secs(10);

/// Intervalo entre duas olhadas nas placas. A mudança precisa ser notada antes de a falta de resposta do par
/// encerrar a conexão, para o motivo ser o certo.
const WATCH: Duration = Duration::from_millis(300);

/// Quanto antes de a credencial vencer o relay é largado.
const MARGIN: Duration = Duration::from_secs(30);

/// Teto de um relay que só o par reservou, quando este lado não recebeu nenhum: o que o sinalizador dá por
/// padrão.
const USUAL: (u32, u32) = (20_000_000, 4_000);

/// Caminhos que este lado oferece.
pub(crate) struct Gathered {
    pub sockets: Sockets,
    pub settings: Settings,
    pub online: Online,
}

/// Junta os caminhos: os endereços das placas, como são vistos de fora e uma reserva no relay.
pub(crate) async fn gather(
    cards: &[Interface],
    servers: &Servers,
    reach: Reach,
    video: bool,
) -> Result<Gathered, WireError> {
    let start = Instant::now();
    let until = start + GATHER;
    let cards: Vec<_> = cards.iter().filter(|c| c.kind != Kind::Virtual).collect();
    if cards.is_empty() {
        return Err(WireError::NoCard);
    }
    // No modo só relay não existe soquete que alcance o par.
    let sockets = Sockets::far(match reach {
        Reach::Any => &cards,
        Reach::RelayOnly => &[],
    });
    let reserve = async {
        match &servers.relay {
            Some(access) => relay::reserve(&cards, access, until).await,
            None => Err(Trouble::Absent),
        }
    };
    let discover = async {
        match reach {
            Reach::Any => stun::discover(&sockets.open, &servers.stun).await.map(Some),
            Reach::RelayOnly => Ok(None),
        }
    };
    let (relay, seen) = tokio::join!(reserve, discover);
    if let (Reach::RelayOnly, Err(trouble)) = (reach, &relay) {
        return Err(WireError::Relay(*trouble));
    }

    let mut paths: Vec<_> = sockets.open.iter().map(|(at, _)| Path::Host(*at)).collect();
    for seen in seen.iter().flatten().flatten().filter(|m| m.is_useful()) {
        paths.push(Path::Reflexive {
            public: seen.public,
            base: seen.base,
        });
    }
    let place = relay
        .as_ref()
        .ok()
        .and_then(|r| r.relayed.zip(Some(r.local)));
    if let Some((relayed, local)) = place {
        paths.push(Path::Relay { relayed, local });
    }

    let fence = if cards.iter().all(|c| c.kind == Kind::Loopback) {
        Fence::Loopback
    } else {
        Fence::Open
    };
    let fence = match reach {
        Reach::Any => fence,
        Reach::RelayOnly => Fence::Relayed(Box::new(fence)),
    };
    let access = servers.relay.as_ref();
    let limits = access.map(|a| (a.max_bits_per_second, a.max_packets_per_second));
    let (bits, packets) = limits.unwrap_or(USUAL);
    let expires = access.map(|a| start + usable(a.valid_for));
    let online = Online {
        troubles: Troubles {
            stun: seen.err(),
            relay: relay.as_ref().err().copied(),
            ..Troubles::default()
        },
        reserved: place
            .zip(relay.as_ref().ok())
            .map(|((at, local), relay)| Reserved {
                at,
                local: local.ip(),
                via: relay.via,
            }),
        relay: relay.ok(),
        only_relay: reach == Reach::RelayOnly,
        homes: homes(&cards),
        watch: Watch::Off,
        opening: None,
        expires,
        image_limit: relay::image_limit(bits, packets),
        route: None,
    };
    let settings = Settings {
        paths,
        fence,
        video,
    };
    Ok(Gathered {
        sockets,
        settings,
        online,
    })
}

/// Por quanto tempo usar uma credencial que vale isto.
fn usable(valid_for: Duration) -> Duration {
    valid_for - MARGIN.min(valid_for / 10)
}

/// Os endereços de cada placa que podem ser vigiados. O deste próprio computador não some.
fn homes(cards: &[&Interface]) -> Vec<Home> {
    let real = cards.iter().filter(|c| c.kind != Kind::Loopback);
    let homes = real.flat_map(|card| {
        let own = card.subnets.iter();
        own.map(|s| Home {
            card: card.index,
            address: s.address,
        })
    });
    homes.collect()
}

/// Um endereço deste computador e a placa que o tem.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Home {
    card: u32,
    address: IpAddr,
}

impl Home {
    /// Se a mesma placa continua ligada e com o mesmo endereço.
    fn is_in(&self, list: &[Interface]) -> bool {
        let mut list = list.iter().filter(|i| i.index == self.card);
        list.any(|i| i.subnets.iter().any(|s| s.address == self.address))
    }
}

/// O endereço que este lado reservou. Continua conhecido depois que o relay é largado.
#[derive(Clone, Copy)]
struct Reserved {
    at: SocketAddr,
    /// Endereço deste computador de onde se fala com o relay.
    local: IpAddr,
    via: RelayTransport,
}

enum Watch {
    Off,
    At(Instant),
    Looking(JoinHandle<Vec<Interface>>),
}

/// O estado a mais de uma conexão pela internet.
pub(crate) struct Online {
    relay: Option<Relay>,
    reserved: Option<Reserved>,
    pub only_relay: bool,
    pub troubles: Troubles,
    homes: Vec<Home>,
    watch: Watch,
    /// Até quando a conexão precisa abrir.
    opening: Option<Instant>,
    /// Quando a credencial do relay deixa de servir.
    expires: Option<Instant>,
    image_limit: u32,
    /// O último caminho visto.
    route: Option<(SocketAddr, SocketAddr)>,
}

impl Online {
    /// Os dois lados se conhecem. O relay passa a atender o par, e os prazos começam.
    pub fn start(&mut self, link: &Link) {
        let now = Instant::now();
        self.opening = Some(now + OPEN);
        if !self.homes.is_empty() {
            self.watch = Watch::At(now + WATCH);
        }
        if let Some(relay) = &mut self.relay {
            relay.permit(now, link.peers());
        }
    }

    /// Anota o que a conexão contou.
    pub fn saw(&mut self, event: &LinkEvent) {
        match event {
            LinkEvent::Up => self.opening = None,
            LinkEvent::Down(_) => self.stop(),
            _ => {}
        }
    }

    /// Devolve a reserva e para de vigiar. O que se aprendeu continua valendo para quem perguntar.
    pub fn stop(&mut self) {
        // Quem espera uma resposta do par desiste antes de o relay ser dado por perdido. Se foi a rede daqui que
        // mudou, a culpa não é dele.
        let blamed = self.is_relayed() && !self.troubles.moved;
        let relay = self.relay.take().filter(|_| blamed);
        if relay.is_some_and(|r| r.is_silent(Instant::now())) {
            self.troubles.relay = Some(Trouble::Lost);
        }
        self.watch = Watch::Off;
        self.opening = None;
        self.expires = None;
    }

    /// Por onde passa o caminho em uso.
    pub fn kind(&self, link: &Link) -> Option<RouteKind> {
        let (from, to) = link.route()?;
        let mine = self.reserved.filter(|r| r.at == from);
        Some(match mine {
            Some(reserved) => RouteKind::Relay(reserved.via),
            // Reservado só pelo par: este computador chega a ele como a qualquer endereço.
            None if link.is_relay(to) => RouteKind::Relay(RelayTransport::Udp),
            None => RouteKind::Direct,
        })
    }

    /// Leva um pacote que sai pelo endereço reservado.
    pub fn transmit(&mut self, datagram: &Datagram) {
        let ours = self.reserved.is_some_and(|r| r.at == datagram.from);
        if let Some(relay) = self.relay.as_mut().filter(|_| ours) {
            relay.send(Instant::now(), datagram.to, &datagram.bytes);
        }
    }

    /// Ajusta a imagem ao caminho, se ele mudou.
    pub fn follow(&mut self, link: &mut Link) -> bool {
        if link.route() == self.route {
            return false;
        }
        let now = Instant::now();
        self.route = link.route();
        self.troubles.route = self.kind(link);
        let relayed = self.is_relayed();
        if let Some(relay) = &mut self.relay {
            relay.set_in_use(now, relayed);
        }
        link.limit_images(now, relayed.then_some(self.image_limit));
        true
    }

    fn is_relayed(&self) -> bool {
        matches!(self.troubles.route, Some(RouteKind::Relay(_)))
    }

    /// Atende o relay e a vigia das placas. `Ready` se algo andou.
    pub fn poll(&mut self, cx: &mut Context<'_>, link: &mut Link) -> Poll<()> {
        let now = Instant::now();
        if let Watch::Looking(looking) = &mut self.watch
            && let Poll::Ready(list) = Pin::new(looking).poll(cx)
        {
            self.watch = Watch::At(now + WATCH);
            // Se a consulta falhou, a próxima responde.
            if let Ok(list) = list {
                self.check(link, &list);
            }
            return Poll::Ready(());
        }
        let (Some(relay), Some(reserved)) = (&mut self.relay, self.reserved) else {
            return Poll::Pending;
        };
        let deliver = |from, bytes: &[u8]| link.receive(now, reserved.at, from, bytes);
        match relay.poll(cx, now, deliver) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Ok(())) => Poll::Ready(()),
            Poll::Ready(Err(Gone)) => {
                self.lose_relay(link, Trouble::Lost);
                Poll::Ready(())
            }
        }
    }

    /// Próximo instante em que [`Online::tick`] precisa ser chamada.
    pub fn deadline(&self) -> Option<Instant> {
        let watch = match self.watch {
            Watch::At(at) => Some(at),
            Watch::Off | Watch::Looking(_) => None,
        };
        let relay = self.relay.as_ref().map(|r| r.deadline());
        let all = [watch, relay, self.opening, self.expires];
        all.into_iter().flatten().min()
    }

    /// Cumpre os prazos vencidos.
    pub fn tick(&mut self, now: Instant, link: &mut Link) {
        let over = |at: Option<Instant>| at.is_some_and(|at| at <= now);
        if over(self.opening) {
            return link.abandon();
        }
        if over(self.expires) {
            self.lose_relay(link, Trouble::Expired);
        }
        if let Some(relay) = &mut self.relay
            && relay.deadline() <= now
            && relay.tick(now).is_err()
        {
            self.lose_relay(link, Trouble::Lost);
        }
        if matches!(self.watch, Watch::At(at) if at <= now) {
            self.watch = Watch::Looking(spawn_blocking(Interface::list));
        }
    }

    /// Encerra se a placa em uso sumiu ou trocou de endereço. Outro caminho pode até existir, mas segui-lo
    /// seria retomar sozinho.
    fn check(&mut self, link: &mut Link, list: &[Interface]) {
        let Some((from, _)) = link.route() else {
            return;
        };
        let mine = self.reserved.filter(|r| r.at == from);
        let local = mine.map_or(from.ip(), |r| r.local);
        let mut homes = self.homes.iter().filter(|h| h.address == local);
        if homes.any(|h| !h.is_in(list)) {
            self.troubles.moved = true;
            link.abandon();
        }
    }

    /// O relay não serve mais. A conexão só continua se não dependia dele.
    fn lose_relay(&mut self, link: &mut Link, why: Trouble) {
        self.expires = None;
        if self.relay.take().is_none() {
            return;
        }
        self.troubles.relay = Some(why);
        let through = link.route().map(|(from, _)| from) == self.reserved.map(|r| r.at);
        if through || self.only_relay {
            link.abandon();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kkvm_transport::Subnet;

    fn card(index: u32, addresses: &[&str]) -> Interface {
        let subnet = |a: &&str| Subnet {
            address: a.parse().expect("endereço"),
            prefix: 24,
        };
        Interface {
            index,
            name: format!("placa{index}"),
            label: String::new(),
            kind: Kind::Wired,
            subnets: addresses.iter().map(subnet).collect(),
        }
    }

    #[test]
    fn o_relay_e_largado_antes_de_a_credencial_vencer() {
        let minute = Duration::from_secs(60);
        assert_eq!(usable(75 * minute), 75 * minute - MARGIN);
        assert_eq!(usable(minute), Duration::from_secs(54));
        assert_eq!(usable(Duration::ZERO), Duration::ZERO);
    }

    #[test]
    fn uma_placa_que_some_ou_troca_de_endereco_e_notada() {
        let before = [
            card(1, &["192.0.2.1", "2001:db8::1"]),
            card(2, &["198.51.100.1"]),
        ];
        let homes = homes(&before.iter().collect::<Vec<_>>());
        assert_eq!(homes.len(), 3);
        let stays = |list: &[Interface]| homes.iter().map(|h| h.is_in(list)).collect::<Vec<_>>();
        assert_eq!(stays(&before), [true, true, true]);
        assert_eq!(stays(&before[1..]), [false, false, true]);
        // Trocou de endereço, ou o endereço foi parar em outra placa.
        assert_eq!(stays(&[card(1, &["192.0.2.9"])]), [false; 3]);
        assert_eq!(stays(&[card(3, &["192.0.2.1"])]), [false; 3]);
        // O próprio computador não some.
        assert!(super::homes(&[&Interface::loopback()]).is_empty());
    }
}
