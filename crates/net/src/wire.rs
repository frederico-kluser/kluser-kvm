use std::future::{Future, poll_fn};
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Instant;

use kkvm_media::{Coded, Format};
use kkvm_transport::{
    Counters, Link, LinkError, LinkEvent, Offered, Pace, Path, SendError, Sent, Settings,
    TrackError,
};
use kkvm_wire::Lane;
use socket2::SockRef;
use tokio::io::ReadBuf;
use tokio::net::UdpSocket;
use tokio::time::Sleep;

use crate::online::{self, Gathered, Online};
use crate::{Interface, Reach, RouteKind, Servers, Trouble, Troubles};

/// Por que a conexão não pôde ser preparada.
#[derive(Debug)]
pub enum WireError {
    /// O sistema recusou um soquete.
    Socket(io::Error),
    /// A pilha recusou os endereços ou a descrição.
    Link(LinkError),
    /// Não há placa de rede para uma sessão pela internet.
    NoCard,
    /// A conexão só pode passar por um relay, e nenhum foi reservado.
    Relay(Trouble),
    /// A conexão só pode passar por um relay, e o par não tem um.
    PeerWithoutRelay,
}

impl std::fmt::Display for WireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Socket(e) => write!(f, "O sistema recusou a conexão: {e}."),
            Self::Link(e) => e.fmt(f),
            Self::NoCard => f.write_str(
                "Este computador não está em nenhuma rede. Conecte o cabo ou o Wi-Fi e tente de novo.",
            ),
            Self::Relay(e) => e.fmt(f),
            Self::PeerWithoutRelay => f.write_str(
                "A conexão só pode passar por um relay, e o outro computador não conseguiu um. Peça a sessão de novo.",
            ),
        }
    }
}

impl std::error::Error for WireError {}

impl From<io::Error> for WireError {
    fn from(e: io::Error) -> Self {
        Self::Socket(e)
    }
}

impl From<LinkError> for WireError {
    fn from(e: LinkError) -> Self {
        Self::Link(e)
    }
}

/// Datagramas atendidos antes de devolver o controle, para uma rajada não atrasar o resto.
const BURST: usize = 64;

/// Conexão sobre soquetes UDP do sistema, conduzida por uma única tarefa.
pub struct Wire {
    link: Link,
    sockets: Sockets,
    /// Só em uma sessão pela internet.
    online: Option<Box<Online>>,
    timer: Pin<Box<Sleep>>,
    /// Prazo para o qual `timer` está armado.
    armed: Option<Instant>,
}

/// Conexão proposta, à espera da resposta do par.
pub struct Proposal {
    offered: Offered,
    sockets: Sockets,
    online: Option<Box<Online>>,
}

pub(crate) struct Sockets {
    pub open: Vec<(SocketAddr, UdpSocket)>,
    buffer: Box<[u8; 2048]>,
    /// Próximo a consultar, para um soquete cheio não calar os outros.
    turn: usize,
}

impl Sockets {
    /// Um soquete por endereço da interface.
    fn open(interface: &Interface, only: Option<IpAddr>) -> io::Result<Self> {
        let mut open = Vec::new();
        for subnet in &interface.subnets {
            if only.is_some_and(|ip| ip != subnet.address) {
                continue;
            }
            let socket = UdpSocket::from_std(interface.udp(subnet.address)?)?;
            open.push((socket.local_addr()?, socket));
        }
        Ok(Self::new(open))
    }

    /// Um soquete por endereço de cada placa, para falar com a internet. O endereço que o sistema recusar fica
    /// de fora, e os outros seguem.
    pub fn far(cards: &[&Interface]) -> Self {
        let mut open = Vec::new();
        for card in cards {
            for subnet in &card.subnets {
                let socket = card.far_udp(subnet.address).and_then(UdpSocket::from_std);
                if let Ok(socket) = socket
                    && let Ok(at) = socket.local_addr()
                {
                    open.push((at, socket));
                }
            }
        }
        Self::new(open)
    }

    fn new(open: Vec<(SocketAddr, UdpSocket)>) -> Self {
        Self {
            open,
            buffer: Box::new([0; 2048]),
            turn: 0,
        }
    }

    fn settings(&self, interface: &Interface, video: bool) -> Settings {
        Settings {
            paths: self.open.iter().map(|(at, _)| Path::Host(*at)).collect(),
            fence: interface.fence(),
            video,
        }
    }

    fn poll_receive(&mut self, cx: &mut Context<'_>) -> Poll<(SocketAddr, SocketAddr, usize)> {
        for _ in 0..self.open.len() {
            self.turn = (self.turn + 1) % self.open.len();
            let (at, socket) = &self.open[self.turn];
            loop {
                let mut buffer = ReadBuf::new(&mut self.buffer[..]);
                match socket.poll_recv_from(cx, &mut buffer) {
                    Poll::Ready(Ok(from)) => {
                        return Poll::Ready((*at, from, buffer.filled().len()));
                    }
                    // Avisos de porta fechada de um envio anterior. O próximo pacote pode chegar.
                    Poll::Ready(Err(_)) => {}
                    Poll::Pending => break,
                }
            }
        }
        Poll::Pending
    }
}

impl Proposal {
    /// Recebe a resposta, já autenticada, e começa a conectar.
    pub fn accept(self, answer: &str) -> Result<Wire, WireError> {
        let link = self.offered.accept(answer, Instant::now());
        let link = link.map_err(|e| explain(e, self.online.as_deref()))?;
        Ok(Wire::new(link, self.sockets, self.online))
    }
}

/// A recusa da pilha, com o que ela quer dizer no modo só relay.
fn explain(e: LinkError, online: Option<&Online>) -> WireError {
    match e {
        LinkError::NoRemotePath if online.is_some_and(|o| o.only_relay) => {
            WireError::PeerWithoutRelay
        }
        e => e.into(),
    }
}

impl Wire {
    /// A propõe. Devolve a descrição a ser assinada e enviada.
    pub fn offer(interface: &Interface, video: bool) -> Result<(Proposal, String), WireError> {
        let sockets = Sockets::open(interface, None)?;
        let settings = sockets.settings(interface, video);
        let (offered, description) = Link::offer(&settings, Instant::now())?;
        let proposal = Proposal {
            offered,
            sockets,
            online: None,
        };
        Ok((proposal, description))
    }

    /// B responde a uma proposta já autenticada. Devolve a descrição a ser assinada e enviada.
    pub fn answer(
        interface: &Interface,
        video: bool,
        offer: &str,
    ) -> Result<(Self, String), WireError> {
        let sockets = Sockets::open(interface, None)?;
        let settings = sockets.settings(interface, video);
        let (link, description) = Link::answer(&settings, offer, Instant::now())?;
        Ok((Self::new(link, sockets, None), description))
    }

    /// A propõe uma conexão pela internet, por estas placas (veja [`Interface::cards`]).
    ///
    /// Demora até três segundos: junta antes todos os endereços deste computador, porque a descrição é
    /// assinada e não pode mudar depois. O que não respondeu fica de fora, e aparece em [`Wire::troubles`].
    /// Pode ser cancelada a qualquer momento, e a reserva no relay é devolvida.
    pub async fn offer_online(
        cards: &[Interface],
        servers: &Servers,
        reach: Reach,
        video: bool,
    ) -> Result<(Proposal, String), WireError> {
        let ready = online::gather(cards, servers, reach, video).await?;
        let (offered, description) = Link::offer(&ready.settings, Instant::now())?;
        let proposal = Proposal {
            offered,
            sockets: ready.sockets,
            online: Some(Box::new(ready.online)),
        };
        Ok((proposal, description))
    }

    /// B responde a uma proposta já autenticada, pela internet. Veja [`Wire::offer_online`].
    pub async fn answer_online(
        cards: &[Interface],
        servers: &Servers,
        reach: Reach,
        video: bool,
        offer: &str,
    ) -> Result<(Self, String), WireError> {
        let Gathered {
            sockets,
            settings,
            online,
        } = online::gather(cards, servers, reach, video).await?;
        let answered = Link::answer(&settings, offer, Instant::now());
        let (link, description) = answered.map_err(|e| explain(e, Some(&online)))?;
        let wire = Self::new(link, sockets, Some(Box::new(online)));
        Ok((wire, description))
    }

    fn new(link: Link, sockets: Sockets, mut online: Option<Box<Online>>) -> Self {
        if let Some(online) = &mut online {
            online.start(&link);
        }
        let mut wire = Self {
            link,
            sockets,
            online,
            timer: Box::pin(tokio::time::sleep_until(Instant::now().into())),
            armed: None,
        };
        wire.flush();
        wire
    }

    /// Próximo acontecimento. Pode ser cancelada a qualquer momento sem perder nada, e depois de
    /// [`LinkEvent::Down`] nunca termina.
    pub async fn next(&mut self) -> LinkEvent {
        poll_fn(|cx| self.poll_next(cx)).await
    }

    fn poll_next(&mut self, cx: &mut Context<'_>) -> Poll<LinkEvent> {
        for _ in 0..BURST {
            if let Some(event) = self.link.event() {
                if let Some(online) = &mut self.online {
                    online.saw(&event);
                }
                return Poll::Ready(event);
            }
            let mut busy = false;
            if let Poll::Ready((at, from, size)) = self.sockets.poll_receive(cx) {
                let bytes = &self.sockets.buffer[..size];
                self.link.receive(Instant::now(), at, from, bytes);
                busy = true;
            }
            if let Some(online) = &mut self.online {
                busy |= online.poll(cx, &mut self.link).is_ready();
            }
            if busy {
                self.flush();
                continue;
            }
            let Some(deadline) = self.deadline() else {
                return Poll::Pending;
            };
            if self.armed != Some(deadline) {
                self.armed = Some(deadline);
                self.timer.as_mut().reset(deadline.into());
            }
            if self.timer.as_mut().poll(cx).is_pending() {
                return Poll::Pending;
            }
            self.armed = None;
            let now = Instant::now();
            self.link.tick(now);
            if let Some(online) = &mut self.online {
                online.tick(now, &mut self.link);
            }
            self.flush();
        }
        cx.waker().wake_by_ref();
        Poll::Pending
    }

    fn deadline(&self) -> Option<Instant> {
        let online = self.online.as_ref().and_then(|o| o.deadline());
        online.into_iter().chain(self.link.deadline()).min()
    }

    /// Envia uma mensagem agora.
    pub fn send(&mut self, lane: Lane, bytes: &[u8]) -> Result<Sent, SendError> {
        let sent = self.link.send(Instant::now(), lane, bytes);
        self.flush();
        sent
    }

    /// Quem respondeu à conexão abre a trilha de um compartilhamento. Veja [`Link::share`].
    pub fn share(&mut self, stream: u16, format: Format, pace: Pace) -> Result<(), TrackError> {
        let opened = self.link.share(Instant::now(), stream, format, pace);
        self.flush();
        opened
    }

    /// Recomeça a medir a rede. Veja [`Link::pace`].
    pub fn pace(&mut self, pace: Pace) {
        self.link.pace(Instant::now(), pace);
        self.flush();
    }

    /// Deixa a rede se esvaziar. Veja [`Link::hold`].
    pub fn hold(&mut self) {
        self.link.hold(Instant::now());
        self.flush();
    }

    /// Muda quanto procurar na rede, sem recomeçar.
    pub fn seek(&mut self, most: u32) {
        self.link.seek(Instant::now(), most);
        self.flush();
    }

    /// Quem propôs a conexão passa a aceitar os quadros de um compartilhamento.
    pub fn watch(&mut self, stream: u16, format: Format) -> Result<(), TrackError> {
        let opened = self.link.watch(Instant::now(), stream, format);
        self.flush();
        opened
    }

    /// Fecha a trilha. O que ainda não saiu é descartado, e o que chegar dela também.
    pub fn close_track(&mut self) {
        self.link.close_track(Instant::now());
        self.flush();
    }

    /// Envia um quadro. Devolve se já cabe outro. Se não couber, [`LinkEvent::Room`] avisa quando couber.
    pub fn show(&mut self, frame: &Coded) -> bool {
        let room = self.link.show(Instant::now(), frame);
        self.flush();
        room
    }

    /// Tempo do último quadro enviado. Veja [`Link::last_shown`].
    pub fn last_shown(&self) -> u32 {
        self.link.last_shown()
    }

    /// Pede a quem mostra um quadro que se decodifique sozinho.
    pub fn refresh(&mut self) {
        self.link.refresh(Instant::now());
        self.flush();
    }

    /// Encerra e avisa o par. Uma reserva no relay é devolvida.
    pub fn close(&mut self) {
        self.link.close();
        self.flush();
        if let Some(online) = &mut self.online {
            online.stop();
        }
    }

    /// Caminho em uso.
    pub fn route(&self) -> Option<(SocketAddr, SocketAddr)> {
        self.link.route()
    }

    /// Se o caminho em uso é direto ou passa por um relay, próprio ou do par. Vale mesmo depois do fim.
    pub fn route_kind(&self) -> Option<RouteKind> {
        match &self.online {
            Some(online) => online.kind(&self.link),
            None => self.link.route().map(|_| RouteKind::Direct),
        }
    }

    /// O que não funcionou em uma sessão pela internet. Explica por que ela não abriu, ou por que caiu.
    pub fn troubles(&self) -> Troubles {
        self.online
            .as_ref()
            .map_or_else(Troubles::default, |o| o.troubles)
    }

    /// Contagens.
    pub fn counters(&self) -> Counters {
        self.link.counters()
    }

    fn flush(&mut self) {
        loop {
            while let Some(datagram) = self.link.transmit() {
                let mut open = self.sockets.open.iter();
                if let Some((_, socket)) = open.find(|(at, _)| *at == datagram.from) {
                    // Sem espaço ou sem rota, o pacote se perde como em qualquer rede, e a pilha repete. O envio
                    // vai direto ao sistema: o tokio recusa tudo até a primeira volta dele, e perderia os
                    // primeiros.
                    let _ = SockRef::from(socket).send_to(&datagram.bytes, &datagram.to.into());
                } else if let Some(online) = &mut self.online {
                    online.transmit(&datagram);
                }
            }
            // Trocar de caminho muda o teto da imagem, e a pilha pode ter algo a dizer sobre isso.
            let mut online = self.online.as_mut();
            if !online.as_mut().is_some_and(|o| o.follow(&mut self.link)) {
                return;
            }
        }
    }
}
