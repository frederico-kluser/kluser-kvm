//! Uma reserva em um relay TURN: consegui-la, passar pacotes por ela e devolvê-la.
//!
//! O protocolo é da `turn-client-proto`, que não toca soquetes. Aqui ficam o fio até o servidor, a escolha
//! entre UDP, TCP e TLS, o teto de envio e a certeza de que o servidor continua lá.

mod line;
mod meter;

use std::cell::Cell;
use std::collections::VecDeque;
use std::io::{self, ErrorKind};
use std::net::{IpAddr, SocketAddr};
use std::ops::{Deref, DerefMut};
use std::task::{Context, Poll, ready};
use std::time::{Duration, Instant};

use kkvm_transport::Peer;
use tokio::runtime::Handle;
use tokio::time::{sleep, sleep_until, timeout, timeout_at};
use turn_client_proto::api::{
    SendError, Transmit, TurnClientApi, TurnConfig, TurnEvent, TurnPollRet, TurnRecvRet,
};
use turn_client_proto::client::TurnClient;
use turn_client_proto::prelude::DelayedTransmitBuild;
use turn_client_proto::tcp::TurnClientTcp;
use turn_client_proto::types::message::{ALLOCATE, REFRESH};
use turn_client_proto::types::stun::attribute::{ErrorCode, Userhash, Username};
use turn_client_proto::types::stun::message::{BINDING, Message, MessageClass, TransactionId};
use turn_client_proto::types::stun::prelude::AttributeStaticType;
use turn_client_proto::types::{Instant as Clock, TransportType, TurnCredentials};
use turn_client_proto::udp::TurnClientUdp;

use crate::race::{self, Running};
use crate::servers::{Target, relay_target};
use crate::stun::Question;
use crate::{Interface, RelayAccess, RelayTransport, Trouble};
use line::{Line, Way, is_refusal};
pub(crate) use meter::image_limit;
use meter::{Meter, is_image};

/// Vantagem de cada transporte sobre o seguinte. UDP é o melhor para as teclas, e TLS o que mais passa.
const HEAD_START: Duration = Duration::from_millis(400);

/// Tentativas ao mesmo tempo em cada transporte.
const TRIES: u8 = 8;

/// Quanto esperar pela resposta ao pedido assinado, antes de deixar outro caminho tentar.
const SIGNED: Duration = Duration::from_millis(1_200);

/// A biblioteca deixa este tempo entre um pedido e o seguinte.
const CADENCE: Duration = Duration::from_millis(50);

/// Quanto insistir em devolver a reserva depois que a sessão acaba.
const LINGER: Duration = Duration::from_secs(2);

/// Endereços do par que o relay é autorizado a atender.
const PEERS: usize = 8;

/// Pacotes que esperam essa autorização.
const EARLY: usize = 16;

/// Sem ouvir nada por este tempo, o relay é consultado: logo, se a conexão passa por um, ou com calma, se ele
/// só está à espera.
const IN_USE: Duration = Duration::from_millis(250);
const AT_REST: Duration = Duration::from_secs(2);

/// Intervalo entre as consultas seguintes, e quantas ficam sem resposta antes de ele ser dado por perdido.
const ASK_EVERY: Duration = Duration::from_millis(250);
const ASKS: u8 = 12;

/// Uma consulta sem resposta por este tempo já põe a culpa nele, se a conexão acabar agora.
const SUSPECT: Duration = Duration::from_millis(200);

/// Menor espera, para um prazo já vencido não virar uma volta sem fim.
const SOON: Duration = Duration::from_millis(1);

/// O relay não serve mais.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Gone;

/// Reserva um endereço pelo primeiro caminho que funcionar.
///
/// As tentativas correm juntas até algum servidor responder. Só uma por vez faz o pedido assinado, e por isso
/// nunca há duas reservas. Credencial recusada e cota cheia encerram tudo: valem para qualquer caminho.
pub(crate) async fn reserve(
    cards: &[&Interface],
    access: &RelayAccess,
    until: Instant,
) -> Result<Relay, Trouble> {
    enum Step {
        Found(String, Result<Vec<SocketAddr>, Trouble>),
        Tried(Result<Relay, Trouble>),
    }
    let start = Instant::now();
    let targets: Vec<_> = access.urls.iter().filter_map(|u| relay_target(u)).collect();
    if targets.is_empty() {
        return Err(Trouble::Unusable);
    }
    let mut trouble = (targets.len() < access.urls.len()).then_some(Trouble::Unusable);
    let mut hosts: Vec<_> = targets.iter().map(|t| t.host.clone()).collect();
    hosts.sort_unstable();
    hosts.dedup();

    let turn = Turn::default();
    let mut running: Running<Step> = Vec::new();
    for host in hosts {
        running.push(Box::pin(async move {
            // A porta é de cada endereço oferecido, e entra depois.
            let found = race::resolve(&host, 0).await;
            Step::Found(host, found)
        }));
    }
    let mut tries = [0; 3];
    while let Ok(Some(step)) = timeout_at(until.into(), race::next(&mut running)).await {
        let failed = match step {
            Step::Tried(Ok(relay)) => return Ok(relay),
            Step::Tried(Err(e @ (Trouble::Credential | Trouble::Quota))) => return Err(e),
            Step::Tried(Err(e)) | Step::Found(_, Err(e)) => e,
            Step::Found(host, Ok(found)) => {
                for target in targets.iter().filter(|t| t.host == host) {
                    let start = start + HEAD_START * rank(&targets, target.via);
                    for (card, from, to) in ways(cards, target.port, &found) {
                        let tries = &mut tries[target.via as usize];
                        if *tries == TRIES {
                            break;
                        }
                        *tries += 1;
                        let way = Way {
                            card,
                            from,
                            to,
                            via: target.via,
                            host: &target.host,
                            authorities: &access.authorities,
                        };
                        let turn = &turn;
                        running.push(Box::pin(async move {
                            sleep_until(start.into()).await;
                            Step::Tried(attempt(&way, access, turn, until).await)
                        }));
                    }
                }
                continue;
            }
        };
        trouble = trouble.max(Some(failed));
    }
    Err(trouble.map_or(Trouble::Silent, |t| t.max(Trouble::Silent)))
}

/// Quantos dos transportes oferecidos são preferíveis a este.
fn rank(targets: &[Target], via: RelayTransport) -> u32 {
    use RelayTransport::{Tcp, Tls, Udp};
    let better = [Udp, Tcp, Tls].into_iter().take_while(|v| *v != via);
    let offered = |v: &RelayTransport| targets.iter().any(|t| t.via == *v);
    better.filter(offered).map(|_| 1).sum()
}

/// De que endereço de cada placa se chega ao servidor, com um endereço dele de cada família.
fn ways<'a>(
    cards: &[&'a Interface],
    port: u16,
    found: &[SocketAddr],
) -> Vec<(&'a Interface, IpAddr, SocketAddr)> {
    let mut ways = Vec::new();
    for v4 in [true, false] {
        let Some(server) = found.iter().find(|a| a.is_ipv4() == v4) else {
            continue;
        };
        for card in cards {
            let mut own = card.subnets.iter().map(|s| s.address);
            if let Some(from) = own.find(|a| a.is_ipv4() == v4) {
                ways.push((*card, from, SocketAddr::new(server.ip(), port)));
            }
        }
    }
    ways
}

/// De quem é a vez de fazer o pedido assinado.
#[derive(Default)]
struct Turn(Cell<bool>);

struct Taken<'a>(&'a Turn);

impl Turn {
    async fn free(&self) {
        while self.0.get() {
            sleep(Duration::from_millis(20)).await;
        }
    }

    async fn take(&self) -> Taken<'_> {
        self.free().await;
        self.0.set(true);
        Taken(self)
    }
}

impl Drop for Taken<'_> {
    fn drop(&mut self) {
        self.0.0.set(false);
    }
}

/// Tenta um caminho até a reserva sair.
async fn attempt(
    way: &Way<'_>,
    access: &RelayAccess,
    turn: &Turn,
    until: Instant,
) -> Result<Relay, Trouble> {
    // Se um caminho melhor já teve resposta, este só começa se aquele falhar.
    turn.free().await;
    let line = Line::open(way, until).await?;
    let tunnel = Tunnel::new(line, way, access).map_err(|_| Trouble::Silent)?;
    let mut relay = Relay(Some(Box::new(tunnel)));
    let tunnel = &mut *relay;
    let (mut taken, mut until) = (None, until);
    while Instant::now() < until {
        let now = Instant::now();
        let clock = tunnel.clock(now);
        while let Some(message) = tunnel.client.poll_transmit(clock) {
            if let Some(id) = signed(&message.data) {
                if taken.is_none() {
                    taken = Some(turn.take().await);
                    until = until.min(Instant::now() + SIGNED);
                }
                tunnel.signed.push(id);
            }
            let sent = tunnel.line.send(&message.data, false);
            sent.map_err(|e| cut(way.via, &e))?;
        }
        while let Some(event) = tunnel.client.poll_event() {
            if let TurnEvent::AllocationCreated(_, at) = event {
                tunnel.relayed = Some(at);
            }
        }
        if tunnel.relayed.is_some() {
            tunnel.pulse.hear(now);
            tunnel.settle(now).map_err(|_| Trouble::Refused)?;
            return Ok(relay);
        }
        let TurnPollRet::WaitUntil(at) = tunnel.client.poll(clock) else {
            return Err(Trouble::Refused);
        };
        let wake = tunnel.instant(at).max(now + SOON).min(until);
        let Ok(received) = timeout_at(wake.into(), tunnel.line.receive()).await else {
            continue;
        };
        let place = received.map_err(|e| cut(way.via, &e))?;
        let bytes = &tunnel.line.bytes()[place];
        if let Some(trouble) = refusal(bytes, &tunnel.signed) {
            // Não há reserva a devolver.
            tunnel.signed.clear();
            return Err(trouble);
        }
        let clock = tunnel.clock(Instant::now());
        let message = Transmit::new(bytes, tunnel.transport, tunnel.server, tunnel.local);
        tunnel.client.recv(message, clock);
    }
    Err(Trouble::Silent)
}

/// O que quer dizer um fio que se rompe antes de a reserva sair.
fn cut(via: RelayTransport, e: &io::Error) -> Trouble {
    match e.kind() {
        // Alguém atendeu, mas não como um relay.
        ErrorKind::InvalidData | ErrorKind::UnexpectedEof => Trouble::Refused,
        ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe
            if via != RelayTransport::Udp =>
        {
            Trouble::Refused
        }
        _ => Trouble::Silent,
    }
}

/// Número do pedido, se ele leva a credencial.
fn signed(bytes: &[u8]) -> Option<TransactionId> {
    let message = Message::from_bytes(bytes).ok()?;
    let user = message.has_attribute(Username::TYPE) || message.has_attribute(Userhash::TYPE);
    user.then(|| message.transaction_id())
}

/// Por que o servidor recusou a reserva, se a resposta é definitiva. A primeira recusa é esperada: traz o que
/// falta para assinar o pedido.
fn refusal(bytes: &[u8], signed: &[TransactionId]) -> Option<Trouble> {
    let message = Message::from_bytes(bytes).ok()?;
    if !message.has_method(ALLOCATE) || !message.has_class(MessageClass::Error) {
        return None;
    }
    let with_credential = signed.contains(&message.transaction_id());
    match message.attribute::<ErrorCode>().map_or(0, |e| e.code()) {
        ErrorCode::STALE_NONCE => None,
        ErrorCode::UNAUTHORIZED if !with_credential => None,
        ErrorCode::UNAUTHORIZED | ErrorCode::WRONG_CREDENTIALS => Some(Trouble::Credential),
        ErrorCode::ALLOCATION_QUOTA_REACHED | ErrorCode::INSUFFICIENT_CAPACITY => {
            Some(Trouble::Quota)
        }
        _ => Some(Trouble::Refused),
    }
}

/// Uma reserva em uso. Soltá-la a devolve ao relay.
pub(crate) struct Relay(Option<Box<Tunnel>>);

impl Deref for Relay {
    type Target = Tunnel;

    fn deref(&self) -> &Tunnel {
        self.0.as_deref().expect("só sai daqui ao ser solta")
    }
}

impl DerefMut for Relay {
    fn deref_mut(&mut self) -> &mut Tunnel {
        self.0.as_deref_mut().expect("só sai daqui ao ser solta")
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        if let Some(tunnel) = self.0.take() {
            tunnel.leave();
        }
    }
}

/// O que há entre este computador e o relay.
pub(crate) struct Tunnel {
    client: TurnClient,
    line: Line,
    transport: TransportType,
    server: SocketAddr,
    /// Endereço deste computador de onde se fala com o relay.
    pub local: SocketAddr,
    pub via: RelayTransport,
    /// Endereço reservado.
    pub relayed: Option<SocketAddr>,
    /// Pedidos de reserva que levaram a credencial.
    signed: Vec<TransactionId>,
    /// O zero do relógio da biblioteca, e quando ela quer ser chamada.
    epoch: Instant,
    wake: Instant,
    /// Endereços do par que o relay foi autorizado a atender, e o que espera essa autorização.
    permitted: Vec<IpAddr>,
    early: VecDeque<(SocketAddr, Vec<u8>)>,
    meter: Meter,
    pulse: Pulse,
    broken: bool,
    scratch: Box<[u8; 2048]>,
}

impl Tunnel {
    fn new(line: Line, way: &Way<'_>, access: &RelayAccess) -> io::Result<Self> {
        let now = Instant::now();
        let local = line.local_addr()?;
        let credentials = TurnCredentials::new(&access.username, &access.credential);
        let mut config = TurnConfig::new(credentials);
        let second = Duration::from_secs(1);
        config.set_request_retransmits(second / 4, second, 8, second);
        let (client, transport) = match way.via {
            RelayTransport::Udp => {
                let client = TurnClientUdp::allocate(local, way.to, config);
                (TurnClient::Udp(client), TransportType::Udp)
            }
            RelayTransport::Tcp | RelayTransport::Tls => {
                let client = TurnClientTcp::allocate(local, way.to, config);
                (TurnClient::Tcp(client), TransportType::Tcp)
            }
        };
        let (bits, packets) = (access.max_bits_per_second, access.max_packets_per_second);
        Ok(Self {
            client,
            line,
            transport,
            server: way.to,
            local,
            via: way.via,
            relayed: None,
            signed: Vec::new(),
            epoch: now,
            wake: now,
            permitted: Vec::new(),
            early: VecDeque::new(),
            meter: Meter::new(now, bits, packets),
            pulse: Pulse::new(now),
            broken: false,
            scratch: Box::new([0; 2048]),
        })
    }

    fn clock(&self, now: Instant) -> Clock {
        let time = now.saturating_duration_since(self.epoch).as_nanos();
        Clock::from_nanos(i64::try_from(time).unwrap_or(i64::MAX))
    }

    fn instant(&self, at: Clock) -> Instant {
        self.epoch + Duration::from_nanos(u64::try_from(at.as_nanos()).unwrap_or(0))
    }

    /// Autoriza o relay a atender o par. Os endereços de relay vêm primeiro: são os que sempre servem.
    pub fn permit(&mut self, now: Instant, peers: &[Peer]) {
        let reachable = |p: &&Peer| p.relayed || !is_private(p.address.ip());
        let mut peers: Vec<_> = peers.iter().filter(reachable).collect();
        peers.sort_by_key(|p| !p.relayed);
        peers.truncate(PEERS);
        let clock = self.clock(now);
        for peer in &peers {
            let ip = peer.address.ip();
            if !self.permitted.contains(&ip) {
                let asked = self.client.create_permission(TransportType::Udp, ip, clock);
                self.permitted.extend(asked.is_ok().then_some(ip));
            }
        }
        // Um canal só encurta o cabeçalho de cada pacote. Se for recusado, a autorização basta.
        for peer in &peers {
            let _ = self
                .client
                .bind_channel(TransportType::Udp, peer.address, clock);
        }
        self.wake = now;
    }

    /// Leva um pacote até um endereço do par.
    pub fn send(&mut self, now: Instant, to: SocketAddr, bytes: &[u8]) {
        if self.meter.admits(now, bytes) {
            self.forward(now, to, bytes);
        }
    }

    fn forward(&mut self, now: Instant, to: SocketAddr, bytes: &[u8]) {
        let clock = self.clock(now);
        match self.client.send_to(TransportType::Udp, to, bytes, clock) {
            Ok(Some(message)) if message.data.len() <= self.scratch.len() => {
                let size = message.data.len();
                let message = message.write_into(&mut self.scratch[..size]);
                if let Err(e) = self.line.send(message.data, is_image(bytes)) {
                    self.fail(&e);
                }
            }
            Err(SendError::NoPermission)
                if self.permitted.contains(&to.ip()) && self.early.len() < EARLY =>
            {
                self.early.push_back((to, bytes.to_vec()));
            }
            _ => {}
        }
    }

    /// Recebe uma mensagem do relay e entrega o pacote do par, se ela trouxer um.
    pub fn poll(
        &mut self,
        cx: &mut Context<'_>,
        now: Instant,
        deliver: impl FnOnce(SocketAddr, &[u8]),
    ) -> Poll<Result<(), Gone>> {
        if self.broken {
            return Poll::Ready(Err(Gone));
        }
        let place = match ready!(self.line.poll_receive(cx)) {
            Ok(place) => place,
            Err(e) => {
                self.fail(&e);
                return Poll::Ready(if self.broken { Err(Gone) } else { Ok(()) });
            }
        };
        self.pulse.hear(now);
        let clock = self.clock(now);
        let bytes = &self.line.bytes()[place];
        let message = Transmit::new(bytes, self.transport, self.server, self.local);
        let handled = match self.client.recv(message, clock) {
            TurnRecvRet::PeerData(data) => {
                deliver(data.peer, data.data());
                false
            }
            TurnRecvRet::Handled => true,
            _ => false,
        };
        Poll::Ready(if handled { self.settle(now) } else { Ok(()) })
    }

    /// Diz se a conexão passa por um relay agora. Se passa, o silêncio dele é notado mais cedo.
    pub fn set_in_use(&mut self, now: Instant, in_use: bool) {
        self.pulse.in_use = in_use;
        self.pulse.due = self.pulse.due.min(now + self.pulse.wait());
    }

    /// Se não responde neste instante. Pode ser só um atraso da rede.
    pub fn is_silent(&self, now: Instant) -> bool {
        self.broken || self.pulse.silent(now)
    }

    /// Próximo instante em que [`Tunnel::tick`] precisa ser chamada.
    pub fn deadline(&self) -> Instant {
        if self.broken {
            return self.epoch;
        }
        self.wake.min(self.pulse.due)
    }

    /// Cumpre o que venceu: repetições, renovações e a consulta a um relay calado.
    pub fn tick(&mut self, now: Instant) -> Result<(), Gone> {
        if now >= self.pulse.due {
            self.pulse.ask(now)?;
            if let Err(e) = self.ask() {
                self.fail(&e);
            }
        }
        if self.broken {
            return Err(Gone);
        }
        if now >= self.wake {
            self.settle(now)?;
        }
        Ok(())
    }

    /// Faz o que a biblioteca pedir, e anota quando voltar a ela.
    fn settle(&mut self, now: Instant) -> Result<(), Gone> {
        let clock = self.clock(now);
        for _ in 0..8 {
            while let Some(event) = self.client.poll_event() {
                self.learn(now, &event);
            }
            while let Some(message) = self.client.poll_transmit(clock) {
                if let Err(e) = self.line.send(&message.data, false) {
                    self.fail(&e);
                }
            }
            match self.client.poll(clock) {
                TurnPollRet::WaitUntil(at) if at > clock => {
                    self.wake = self.instant(at);
                    return Ok(());
                }
                TurnPollRet::WaitUntil(_) => {}
                // A reserva venceu, ou o relay não quis renová-la.
                _ => return Err(Gone),
            }
        }
        self.wake = now + SOON;
        Ok(())
    }

    fn learn(&mut self, now: Instant, event: &TurnEvent) {
        match *event {
            TurnEvent::PermissionCreated(_, ip) => {
                for (to, bytes) in std::mem::take(&mut self.early) {
                    if to.ip() == ip {
                        self.forward(now, to, &bytes);
                    } else {
                        self.early.push_back((to, bytes));
                    }
                }
            }
            TurnEvent::PermissionCreateFailed(_, ip) => {
                self.permitted.retain(|p| *p != ip);
                self.early.retain(|(to, _)| to.ip() != ip);
            }
            _ => {}
        }
    }

    /// Manda ao relay um pedido que qualquer um responde. Há servidores que ignoram o primeiro tipo.
    fn ask(&mut self) -> io::Result<()> {
        let kind = [REFRESH, BINDING][usize::from(self.pulse.asked % 2)];
        self.line.send(&Question::new(kind).bytes, false)
    }

    /// Um erro do fio. Em UDP, um aviso de porta fechada pode ser engano, e o segundo seguido não.
    fn fail(&mut self, e: &io::Error) {
        let refused = is_refusal(e);
        match self.line {
            Line::Stream(_) => self.broken = true,
            Line::Udp { .. } if !refused => {}
            Line::Udp { .. } if self.pulse.refused => self.broken = true,
            Line::Udp { .. } => {
                self.pulse.refused = true;
                self.broken |= self.ask().is_err();
            }
        }
    }

    /// Devolve a reserva. O pedido sai já, e a confirmação é esperada à parte, sem segurar ninguém.
    fn leave(mut self: Box<Self>) {
        if self.signed.is_empty() || self.broken {
            return;
        }
        self.release();
        if let Ok(runtime) = Handle::try_current() {
            runtime.spawn(async move {
                let _ = timeout(LINGER, self.finish()).await;
            });
        }
    }

    fn release(&mut self) {
        // Adianta o relógio da biblioteca: o pedido não espera a vez dele.
        let clock = self.clock(Instant::now() + CADENCE);
        if self.client.delete(clock).is_ok() {
            while let Some(message) = self.client.poll_transmit(clock) {
                let _ = self.line.send(&message.data, false);
            }
        }
    }

    /// Repete a devolução até o relay confirmar.
    async fn finish(mut self: Box<Self>) {
        loop {
            let now = Instant::now();
            let clock = self.clock(now);
            while let Some(event) = self.client.poll_event() {
                // A reserva saiu depois que quem a pediu desistiu.
                if let TurnEvent::AllocationCreated(_, at) = event {
                    self.relayed = Some(at);
                    self.release();
                }
            }
            let mut wake = now + LINGER;
            if self.relayed.is_some() {
                while let Some(message) = self.client.poll_transmit(clock) {
                    if self.line.send(&message.data, false).is_err() {
                        return;
                    }
                }
                let TurnPollRet::WaitUntil(at) = self.client.poll(clock) else {
                    return;
                };
                wake = self.instant(at).max(now + SOON);
            }
            let Ok(received) = timeout_at(wake.into(), self.line.receive()).await else {
                continue;
            };
            let Ok(place) = received else {
                return;
            };
            let clock = self.clock(Instant::now());
            let bytes = &self.line.bytes()[place];
            let message = Transmit::new(bytes, self.transport, self.server, self.local);
            self.client.recv(message, clock);
        }
    }
}

/// Se só existe dentro de uma rede local. Um relay na internet não chega a ele.
fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            // 100.64.0.0/10 é dos provedores que põem vários clientes atrás de um endereço.
            let shared = ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64;
            ip.is_private() || ip.is_link_local() || shared
        }
        IpAddr::V6(ip) => ip.is_unique_local() || ip.is_unicast_link_local(),
    }
}

/// Se o relay continua lá.
struct Pulse {
    /// Se a conexão passa por um relay.
    in_use: bool,
    /// Quando consultá-lo, se nada chegar antes.
    due: Instant,
    /// Consultas seguidas sem resposta, e quando saiu a primeira.
    asked: u8,
    since: Option<Instant>,
    /// O sistema avisou que ninguém escuta lá, e nada chegou depois disso.
    refused: bool,
}

impl Pulse {
    fn new(now: Instant) -> Self {
        Self {
            in_use: false,
            due: now + AT_REST,
            asked: 0,
            since: None,
            refused: false,
        }
    }

    fn wait(&self) -> Duration {
        if self.in_use { IN_USE } else { AT_REST }
    }

    fn hear(&mut self, now: Instant) {
        self.due = now + self.wait();
        (self.asked, self.since, self.refused) = (0, None, false);
    }

    fn silent(&self, now: Instant) -> bool {
        self.since
            .is_some_and(|since| now.saturating_duration_since(since) >= SUSPECT)
    }

    /// Mais uma consulta, ou o fim da paciência.
    fn ask(&mut self, now: Instant) -> Result<(), Gone> {
        if self.asked == ASKS {
            return Err(Gone);
        }
        self.asked += 1;
        self.since.get_or_insert(now);
        self.due = now + ASK_EVERY;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use turn_client_proto::types::stun::message::{MessageWriteVec, Method};
    use turn_client_proto::types::stun::prelude::{MessageWrite, MessageWriteExt};

    #[test]
    fn a_recusa_do_relay_diz_o_motivo() {
        let refuse = |method: Method, code: u16, with_credential: bool| {
            let mut request = Message::builder_request(method, MessageWriteVec::new());
            if with_credential {
                let user = Username::new("alguém").expect("cabe");
                request.add_attribute(&user).expect("cabe");
            }
            let request = request.finish();
            let id = signed(&request);
            assert_eq!(id.is_some(), with_credential);
            let request = Message::from_bytes(&request).expect("pedido");
            let mut reply = Message::builder_error(&request, MessageWriteVec::new());
            let code = ErrorCode::new(code, "").expect("código");
            reply.add_attribute(&code).expect("cabe");
            refusal(&reply.finish(), id.as_slice())
        };
        // O servidor sempre recusa o primeiro pedido, que vai sem credencial.
        assert_eq!(refuse(ALLOCATE, 401, false), None);
        for (code, trouble) in [
            (401, Some(Trouble::Credential)),
            (441, Some(Trouble::Credential)),
            (486, Some(Trouble::Quota)),
            (508, Some(Trouble::Quota)),
            (438, None),
            (300, Some(Trouble::Refused)),
            (403, Some(Trouble::Refused)),
            (437, Some(Trouble::Refused)),
        ] {
            assert_eq!(refuse(ALLOCATE, code, true), trouble, "{code}");
        }
        // A recusa de outro pedido não é a da reserva.
        assert_eq!(refuse(REFRESH, 486, true), None);
    }

    #[test]
    fn o_silencio_conta_desde_a_consulta_e_uma_resposta_o_desfaz() {
        let start = Instant::now();
        let mut pulse = Pulse::new(start);
        pulse.in_use = true;
        pulse.hear(start);
        // O executor só voltou a correr 100 ms depois do prazo da consulta.
        let sent = pulse.due + Duration::from_millis(100);
        assert!(!pulse.silent(sent));
        pulse.ask(sent).unwrap();
        assert!(!pulse.silent(start + Duration::from_millis(500)));
        assert!(!pulse.silent(sent + Duration::from_millis(199)));
        assert!(pulse.silent(sent + Duration::from_millis(200)));
        pulse.hear(sent + Duration::from_millis(201));
        assert!(!pulse.silent(sent + Duration::from_millis(202)));
    }

    #[test]
    fn um_relay_calado_e_consultado_antes_de_ser_dado_por_perdido() {
        let start = Instant::now();
        let mut pulse = Pulse::new(start);
        for (in_use, patience) in [(false, 5_000), (true, 3_250)] {
            pulse.in_use = in_use;
            pulse.hear(start);
            let mut asked = Vec::new();
            let end = loop {
                let at = pulse.due;
                if pulse.ask(at).is_err() {
                    break at;
                }
                asked.push(at - start);
            };
            assert_eq!(asked[..2], [pulse.wait(), pulse.wait() + ASK_EVERY]);
            assert_eq!(asked.len(), usize::from(ASKS));
            assert_eq!(end - start, Duration::from_millis(patience));
        }
        // Depois de o computador dormir, as consultas acontecem do mesmo jeito.
        pulse.hear(start);
        let late = start + Duration::from_secs(3_600);
        assert_eq!(pulse.ask(late), Ok(()));
        assert_eq!(pulse.due, late + ASK_EVERY);
    }

    #[test]
    fn cada_transporte_espera_so_os_oferecidos_antes_dele() {
        use RelayTransport::{Tcp, Tls, Udp};
        let targets = |list: &[&str]| -> Vec<_> {
            let list = list.iter().map(|u| relay_target(u).expect("endereço"));
            list.collect()
        };
        let all = targets(&["turns:r:443", "turn:r?transport=tcp", "turn:r", "turn:r:53"]);
        assert_eq!([Udp, Tcp, Tls].map(|v| rank(&all, v)), [0, 1, 2]);
        assert_eq!(rank(&targets(&["turns:r:443"]), Tls), 0);
        assert_eq!(rank(&targets(&["turns:r:443", "turn:r"]), Tls), 1);
    }

    #[test]
    fn o_relay_nao_e_autorizado_a_atender_redes_locais() {
        for (ip, private) in [
            ("10.0.0.1", true),
            ("192.168.1.2", true),
            ("172.16.0.1", true),
            ("169.254.1.1", true),
            ("100.64.0.1", true),
            ("100.128.0.1", false),
            ("198.51.100.1", false),
            ("fd00::1", true),
            ("2001:db8::1", false),
        ] {
            assert_eq!(is_private(ip.parse().expect("ip")), private, "{ip}");
        }
    }
}
