use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use kkvm_media::Coded;
use kkvm_wire::{Lane, MAX_PACKET};
use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
use str0m::channel::{ChannelConfig, ChannelId, Reliability};
use str0m::config::DtlsVersion;
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc};

use crate::Fence;
use crate::arq::{self, Arq, Broken};

use images::Images;
pub use images::{Measure, Pace, TrackError};

mod images;

/// Quanto pode estar a caminho em cada via antes de a próxima mensagem esperar. Um movimento que não
/// couber é substituído pela próxima amostra, que já inclui tudo o que esta diria. Uma transição é
/// repetida depois.
const IN_FLIGHT_LIMIT: usize = 4 * 1024;

/// Cadência dos avisos de abertura, até ouvir o par.
const GREET_EVERY: Duration = Duration::from_millis(50);

/// Endereço local oferecido ao par.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Path {
    /// Soquete desta máquina.
    Host(SocketAddr),
    /// O mesmo soquete visto de fora de um NAT.
    Reflexive {
        /// Endereço público.
        public: SocketAddr,
        /// Soquete local.
        base: SocketAddr,
    },
    /// Endereço reservado em um relay.
    Relay {
        /// Endereço no relay.
        relayed: SocketAddr,
        /// Soquete local que fala com o relay.
        local: SocketAddr,
    },
}

/// Como abrir uma conexão.
#[derive(Clone, Debug)]
pub struct Settings {
    /// Endereços locais.
    pub paths: Vec<Path>,
    /// Endereços permitidos.
    pub fence: Fence,
    /// Se a imagem da tela pode passar por aqui. A trilha só existe enquanto alguém mostra.
    pub video: bool,
}

/// Endereço que o par ofereceu na descrição assinada.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Peer {
    /// Onde ele recebe.
    pub address: SocketAddr,
    /// Se foi reservado em um relay, em vez de ser do próprio par.
    pub relayed: bool,
}

/// Datagrama UDP.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Datagram {
    /// Soquete local de onde sai.
    pub from: SocketAddr,
    /// Destino.
    pub to: SocketAddr,
    /// Conteúdo, já cifrado.
    pub bytes: Vec<u8>,
}

/// Por que não foi possível preparar a conexão.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkError {
    /// Não há endereço local utilizável.
    NoLocalPath,
    /// Nenhum endereço do par é permitido.
    NoRemotePath,
    /// A descrição do par não é a esperada.
    BadDescription,
    /// Falha interna da pilha.
    Internal,
}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoLocalPath => "Este computador não tem endereço na rede escolhida.",
            Self::NoRemotePath => "O outro computador não está na rede escolhida.",
            Self::BadDescription => "A descrição da conexão é inválida.",
            Self::Internal => "A conexão falhou ao iniciar.",
        })
    }
}

impl std::error::Error for LinkError {}

/// Por que a conexão terminou.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Down {
    /// Encerrada por este lado.
    Local,
    /// Encerrada pelo par.
    Remote,
    /// Nenhum caminho funciona mais.
    PathLost,
    /// O par abriu um canal fora do combinado.
    ExtraChannel,
    /// Mensagem fora do formato, daqui ou do par.
    Malformed,
    /// O par parou de confirmar a entrada.
    Stalled,
    /// Há entrada demais sem confirmação. Entregar comandos velhos seria pior do que encerrar.
    Overload,
    /// Um pacote sairia para um endereço proibido.
    Fence,
    /// Falha interna da pilha.
    Internal,
}

/// O que aconteceu na conexão.
#[derive(Debug, PartialEq, Eq)]
pub enum LinkEvent {
    /// As três vias estão abertas nos dois lados e o par foi autenticado pelo certificado combinado. Sempre
    /// vem antes da primeira mensagem.
    Up,
    /// Chegou uma mensagem.
    Packet(Lane, Vec<u8>),
    /// Chegou um quadro.
    Image {
        /// O quadro.
        frame: Coded,
        /// Tempo dele na trilha, na unidade do RTP. Cresce a cada quadro e dá a volta em 32 bits.
        time: u32,
        /// Se nenhum se perdeu entre o anterior e ele.
        contiguous: bool,
    },
    /// Quem assiste precisa de um quadro que se decodifique sozinho.
    Refresh,
    /// O último quadro terminou de sair, e cabe outro.
    Room,
    /// Como está o caminho dos quadros. Vem o tempo todo, enquanto este lado pode mostrar a tela.
    Measure(Measure),
    /// A conexão terminou. Nada mais chega depois disto.
    Down(Down),
}

/// Destino de um envio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sent {
    /// Entregue à pilha.
    Queued,
    /// Descartado, porque ainda há amostras a caminho. A próxima cobre esta.
    Skipped,
}

/// Por que um envio não foi aceito.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendError {
    /// A conexão não está aberta.
    NotUp,
    /// A via confiável acumulou mais do que o limite. A conexão foi encerrada.
    Overload,
    /// Maior do que um pacote. As vias só levam entrada e avisos, e um quadro da tela não passa por elas nem por
    /// engano. A conexão foi encerrada.
    TooBig,
}

/// Contagens da conexão. Nenhuma identifica conteúdo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    /// Datagramas recebidos.
    pub received: u64,
    /// Datagramas enviados.
    pub sent: u64,
    /// Bytes recebidos.
    pub bytes_received: u64,
    /// Bytes enviados.
    pub bytes_sent: u64,
    /// Datagramas recusados pela origem ou por não pertencerem à conexão.
    pub refused: u64,
    /// Amostras substituídas antes de sair.
    pub skipped: u64,
    /// Transições enviadas de novo.
    pub repeated: u64,
}

/// Conexão entre as duas pontas.
pub struct Link {
    rtc: Rtc,
    fence: Fence,
    lanes: [ChannelId; 3],
    open: [bool; 3],
    /// Algo já chegou do par, o que só acontece depois que ele abriu.
    heard: bool,
    up: bool,
    /// Quando avisar o par de que este lado abriu.
    greet_at: Option<Instant>,
    down: Option<Down>,
    arq: Arq,
    now: Instant,
    deadline: Instant,
    events: VecDeque<LinkEvent>,
    outgoing: VecDeque<Datagram>,
    route: Option<(SocketAddr, SocketAddr)>,
    peers: Vec<Peer>,
    counters: Counters,
    images: Images,
}

/// Conexão proposta por A, à espera da resposta de B.
pub struct Offered {
    link: Link,
    pending: SdpPendingOffer,
}

/// Canais combinados por fora: os dois lados os criam com o mesmo número, e nenhum é negociado
/// depois. Assim, qualquer abertura vinda do par é uma violação.
///
/// Nenhum depende da retransmissão do SCTP: a via de entrada tem a sua, em [`crate::arq`], e nas outras cada mensagem
/// substitui a anterior. Mas a escolha dele importa. Se ele desistisse na primeira falta, uma fila na rede o faria
/// trocar avisos de desistência e confirmações sem parar, até tomar toda a vazão. Se não desistisse nunca, uma
/// mensagem perdida duas vezes seguraria as outras por um segundo ou mais. Com o prazo em que a sessão acabaria de
/// qualquer jeito, nenhum dos dois acontece.
fn channel(lane: Lane) -> ChannelConfig {
    ChannelConfig {
        label: lane.label().into(),
        ordered: false,
        reliability: Reliability::MaxPacketLifetime {
            lifetime: arq::PATIENCE.as_millis() as u16,
        },
        negotiated: Some(lane as u16),
        protocol: String::new(),
    }
}

/// Maior mensagem em qualquer via.
const MAX_MESSAGE: usize = MAX_PACKET + arq::HEADER;

fn build(settings: &Settings, images: &Images, now: Instant) -> Result<Rtc, LinkError> {
    let config = Rtc::builder()
        .set_crypto_provider(Arc::new(str0m::crypto::from_feature_flags()))
        .set_dtls_version(DtlsVersion::Dtls13)
        .set_sctp_max_message_size(MAX_MESSAGE as u32);
    let mut rtc = images.configure(config).build(now);
    let mut added = 0;
    for path in &settings.paths {
        let candidate = match *path {
            Path::Host(address) => Candidate::host(address, Protocol::Udp),
            Path::Reflexive { public, base } => {
                Candidate::server_reflexive(public, base, Protocol::Udp)
            }
            Path::Relay { relayed, local } => Candidate::relayed(relayed, local, Protocol::Udp),
        };
        if let Ok(candidate) = candidate
            && rtc.add_local_candidate(candidate).is_some()
        {
            added += 1;
        }
    }
    if added == 0 {
        return Err(LinkError::NoLocalPath);
    }
    Ok(rtc)
}

/// Confere as seções da descrição e retira os endereços que este lado não aceita, antes que a pilha
/// os veja. Devolve o que sobrou e os endereços aceitos.
fn screen(description: &str, fence: &Fence) -> Result<(String, Vec<Peer>), LinkError> {
    let mut kept = String::with_capacity(description.len());
    let (mut data, mut peers) = (0, Vec::new());
    for line in description.lines() {
        if let Some(section) = line.strip_prefix("m=") {
            match section.split(' ').next() {
                Some("application") => data += 1,
                // A imagem é combinada depois, pela via confiável, e nunca aqui.
                _ => return Err(LinkError::BadDescription),
            }
        }
        if let Some(candidate) = line.strip_prefix("a=candidate:") {
            // <fundação> <componente> <protocolo> <prioridade> <endereço> <porta> typ <tipo>
            let fields: Vec<_> = candidate.split(' ').collect();
            let peer = match fields.as_slice() {
                [_, _, protocol, _, ip, port, "typ", kind, ..]
                    if protocol.eq_ignore_ascii_case("udp") =>
                {
                    let address = ip.parse().ok().zip(port.parse().ok());
                    address.map(|(ip, port)| Peer {
                        address: SocketAddr::new(ip, port),
                        relayed: *kind == "relay",
                    })
                }
                _ => None,
            };
            let accepted =
                |p: &Peer| fence.allows(p.address) && (p.relayed || !fence.wants_relay());
            let Some(peer) = peer.filter(accepted) else {
                continue;
            };
            peers.push(peer);
        }
        kept.push_str(line);
        kept.push_str("\r\n");
    }
    if data != 1 {
        return Err(LinkError::BadDescription);
    }
    if peers.is_empty() {
        return Err(LinkError::NoRemotePath);
    }
    Ok((kept, peers))
}

impl Offered {
    /// Recebe a resposta, já autenticada, e começa a conectar.
    pub fn accept(self, answer: &str, now: Instant) -> Result<Link, LinkError> {
        let Self { mut link, pending } = self;
        let (answer, peers) = screen(answer, &link.fence)?;
        link.peers = peers;
        let answer = SdpAnswer::from_sdp_string(&answer).map_err(|_| LinkError::BadDescription)?;
        link.rtc
            .sdp_api()
            .accept_answer(pending, answer)
            .map_err(|_| LinkError::BadDescription)?;
        link.tick(now);
        Ok(link)
    }
}

impl Link {
    /// A propõe a conexão. Devolve a descrição a ser assinada e enviada.
    pub fn offer(settings: &Settings, now: Instant) -> Result<(Offered, String), LinkError> {
        let images = Images::new(settings.video, false);
        let mut rtc = build(settings, &images, now)?;
        let mut api = rtc.sdp_api();
        let lanes = Lane::ALL.map(|lane| api.add_channel_with_config(channel(lane)));
        let (offer, pending) = api.apply().ok_or(LinkError::Internal)?;
        let offered = Offered {
            link: Self::new(rtc, lanes, settings, images, now),
            pending,
        };
        Ok((offered, offer.to_sdp_string()))
    }

    /// B responde a uma proposta, já autenticada. Devolve a descrição a ser assinada e enviada.
    pub fn answer(
        settings: &Settings,
        offer: &str,
        now: Instant,
    ) -> Result<(Self, String), LinkError> {
        let (offer, peers) = screen(offer, &settings.fence)?;
        let offer = SdpOffer::from_sdp_string(&offer).map_err(|_| LinkError::BadDescription)?;
        let images = Images::new(settings.video, true);
        let mut rtc = build(settings, &images, now)?;
        let answer = rtc
            .sdp_api()
            .accept_offer(offer)
            .map_err(|_| LinkError::BadDescription)?;
        let lanes = Lane::ALL.map(|lane| rtc.direct_api().create_data_channel(channel(lane)));
        let mut link = Self::new(rtc, lanes, settings, images, now);
        link.peers = peers;
        link.tick(now);
        Ok((link, answer.to_sdp_string()))
    }

    fn new(
        rtc: Rtc,
        lanes: [ChannelId; 3],
        settings: &Settings,
        images: Images,
        now: Instant,
    ) -> Self {
        Self {
            rtc,
            fence: settings.fence.clone(),
            lanes,
            open: [false; 3],
            heard: false,
            up: false,
            greet_at: None,
            down: None,
            arq: Arq::default(),
            now,
            deadline: now,
            events: VecDeque::new(),
            outgoing: VecDeque::new(),
            route: None,
            peers: Vec::new(),
            counters: Counters::default(),
            images,
        }
    }

    /// Se um datagrama pode vir deste endereço, ou ir para ele.
    fn allows(&self, address: SocketAddr) -> bool {
        self.fence.allows(address) && (!self.fence.wants_relay() || self.is_relay(address))
    }

    /// Se o par reservou este endereço em um relay, segundo a descrição que assinou.
    pub fn is_relay(&self, address: SocketAddr) -> bool {
        let mut peers = self.peers.iter();
        peers.any(|p| p.relayed && p.address == address)
    }

    /// Endereços do par que este lado aceitou.
    pub fn peers(&self) -> &[Peer] {
        &self.peers
    }

    /// Entrega um datagrama recebido no soquete `at`, vindo de `from`.
    pub fn receive(&mut self, now: Instant, at: SocketAddr, from: SocketAddr, bytes: &[u8]) {
        if self.down.is_some() {
            return;
        }
        let input = self
            .allows(from)
            .then(|| Receive::new(Protocol::Udp, from, at, bytes).ok())
            .flatten()
            .map(|r| Input::Receive(now, r));
        // Só segue o que vem de um endereço conhecido, ou uma verificação de caminho com a senha
        // desta conexão.
        let Some(input) = input.filter(|i| self.rtc.accepts(i)) else {
            self.counters.refused += 1;
            return;
        };
        self.counters.received += 1;
        self.counters.bytes_received += bytes.len() as u64;
        self.advance(now, input);
    }

    /// Avança o tempo. Chame em [`Self::deadline`], ou antes.
    pub fn tick(&mut self, now: Instant) {
        if self.down.is_none() {
            self.advance(now, Input::Timeout(now));
        }
    }

    /// Entrega algo à pilha, retira o que ela tem a dizer e cuida das repetições.
    fn advance(&mut self, now: Instant, input: Input) {
        self.now = now;
        if self.rtc.handle_input(input).is_err() {
            return self.end(Down::Internal);
        }
        self.drain();
        if self.down.is_some() {
            return;
        }
        if self.greet_at.is_some_and(|at| now >= at) {
            self.write(Lane::Input, &arq::greeting(self.up));
            self.greet_at = (!self.up).then(|| now + GREET_EVERY);
            self.drain();
        }
        match self.arq.due(now) {
            Ok(messages) if messages.is_empty() => {}
            Ok(messages) => {
                for message in messages {
                    self.write(Lane::Input, &message);
                }
                self.drain();
            }
            Err(why) => self.broken(why),
        }
        self.check_room();
    }

    fn broken(&mut self, why: Broken) {
        self.end(match why {
            Broken::Stalled => Down::Stalled,
            Broken::Malformed => Down::Malformed,
        });
    }

    /// Quando [`Self::tick`] precisa ser chamado.
    pub fn deadline(&self) -> Option<Instant> {
        let own = [self.arq.deadline(), self.greet_at];
        let first = own.into_iter().flatten().fold(self.deadline, Instant::min);
        self.down.is_none().then_some(first)
    }

    /// Envia uma mensagem.
    pub fn send(&mut self, now: Instant, lane: Lane, bytes: &[u8]) -> Result<Sent, SendError> {
        if self.up {
            // O relógio da pilha precisa estar em dia para medir o tempo de ida e volta.
            self.advance(now, Input::Timeout(now));
        }
        if !self.up {
            return Err(SendError::NotUp);
        }
        if bytes.len() > MAX_PACKET {
            self.end(Down::Malformed);
            return Err(SendError::TooBig);
        }
        if lane == Lane::Input {
            let Some(message) = self.arq.push(now, bytes).map(<[u8]>::to_vec) else {
                self.end(Down::Overload);
                return Err(SendError::Overload);
            };
            // Se não couber agora, sai na próxima repetição.
            self.write(lane, &message);
        } else if !self.write(lane, bytes) {
            self.counters.skipped += 1;
            return Ok(Sent::Skipped);
        }
        self.drain();
        Ok(Sent::Queued)
    }

    /// Escreve em um canal, se há espaço. Depois é preciso chamar [`Self::drain`].
    fn write(&mut self, lane: Lane, message: &[u8]) -> bool {
        let Some(mut channel) = self.rtc.channel(self.lanes[lane as usize]) else {
            return false;
        };
        channel.buffered_amount() + message.len() <= IN_FLIGHT_LIMIT
            && matches!(channel.write(true, message), Ok(true))
    }

    /// Próximo datagrama a enviar.
    pub fn transmit(&mut self) -> Option<Datagram> {
        self.outgoing.pop_front()
    }

    /// Próximo acontecimento.
    pub fn event(&mut self) -> Option<LinkEvent> {
        self.events.pop_front()
    }

    /// Encerra. Ainda há datagramas de despedida em [`Self::transmit`].
    pub fn close(&mut self) {
        if self.down.is_some() {
            return;
        }
        let _ = self.rtc.close();
        self.drain();
        self.end(Down::Local);
    }

    /// Encerra porque o caminho acabou, quando quem cuida dos soquetes sabe antes da pilha. Não há despedida.
    pub fn abandon(&mut self) {
        self.end(Down::PathLost);
    }

    /// Caminho em uso: soquete local e endereço do par ou do relay.
    pub fn route(&self) -> Option<(SocketAddr, SocketAddr)> {
        self.route
    }

    /// Contagens.
    pub fn counters(&self) -> Counters {
        Counters {
            repeated: self.arq.repeats,
            ..self.counters
        }
    }

    fn end(&mut self, why: Down) {
        if self.down.is_none() {
            self.down = Some(why);
            self.up = false;
            self.events.push_back(LinkEvent::Down(why));
        }
    }

    /// Retira tudo o que a pilha tem a dizer. Precisa ser chamado depois de qualquer mudança nela.
    fn drain(&mut self) {
        let mut sent = false;
        while self.down.is_none() {
            match self.rtc.poll_output() {
                Ok(Output::Timeout(at)) => {
                    self.deadline = at;
                    if !self.rtc.is_alive() {
                        return self.end(Down::Remote);
                    }
                    // A pilha solta um pacote de imagem por vez, e quer o relógio entre um e outro. Voltar ao
                    // sistema a cada um custaria até um milissegundo por pacote.
                    if !std::mem::take(&mut sent) || at > self.now {
                        return;
                    }
                    if self.rtc.handle_input(Input::Timeout(self.now)).is_err() {
                        self.end(Down::Internal);
                    }
                }
                Ok(Output::Transmit(packet)) => {
                    sent = true;
                    // Última barreira: nenhum datagrama sai para fora do que foi escolhido.
                    if !self.allows(packet.destination) {
                        self.end(Down::Fence);
                        return;
                    }
                    let bytes: Vec<u8> = packet.contents.into();
                    // Verificações de caminho começam com 0 ou 1. O resto é tráfego da conexão.
                    if bytes.first().is_some_and(|b| *b >= 20) {
                        self.route = Some((packet.source, packet.destination));
                    }
                    self.counters.sent += 1;
                    self.counters.bytes_sent += bytes.len() as u64;
                    self.outgoing.push_back(Datagram {
                        from: packet.source,
                        to: packet.destination,
                        bytes,
                    });
                }
                Ok(Output::Event(event)) => self.handle(event),
                Err(_) => self.end(Down::Internal),
            }
        }
    }

    /// Declara a conexão aberta quando este lado pode receber e já ouviu o par.
    ///
    /// Um lado abre antes do outro, e a mensagem que abriria o segundo pode se perder. Se o primeiro já
    /// contasse com ele, encerraria por falta de resposta antes de o SCTP repetir a abertura.
    fn rise(&mut self) {
        if self.up || !self.heard || self.open != [true; 3] {
            return;
        }
        self.up = true;
        self.greet_at = Some(self.now);
        self.events.push_back(LinkEvent::Up);
        self.deliver();
    }

    fn take(&mut self, lane: Lane, message: Vec<u8>) {
        if lane != Lane::Input {
            // As vias com perda não guardam o que veio antes da abertura.
            if self.up {
                self.events.push_back(LinkEvent::Packet(lane, message));
            }
            return;
        }
        match arq::read_greeting(&message) {
            // Ele ainda não ouviu este lado, e só abre quando ouvir.
            Some(false) if self.up => self.greet_at = Some(self.now),
            Some(_) => {}
            None => match self.arq.receive(self.now, &message) {
                Ok(()) => self.deliver(),
                Err(why) => self.broken(why),
            },
        }
    }

    /// Entrega o que está em ordem. O que chega antes da abertura espera por ela.
    fn deliver(&mut self) {
        while self.up
            && let Some(ready) = self.arq.ready()
        {
            self.events.push_back(LinkEvent::Packet(Lane::Input, ready));
        }
    }

    fn lane_of(&self, id: ChannelId) -> Option<Lane> {
        Lane::ALL
            .into_iter()
            .find(|l| self.lanes[*l as usize] == id)
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::ChannelOpen(id, _) => match self.lane_of(id) {
                Some(lane) => {
                    self.open[lane as usize] = true;
                    if self.open == [true; 3] {
                        self.greet_at = Some(self.now);
                        self.rise();
                    }
                }
                None => self.end(Down::ExtraChannel),
            },
            Event::ChannelData(message) => match self.lane_of(message.id) {
                Some(_) if !message.binary || message.data.len() > MAX_MESSAGE => {
                    self.end(Down::Malformed);
                }
                Some(lane) => {
                    self.heard = true;
                    self.rise();
                    self.take(lane, message.data);
                }
                None => self.end(Down::ExtraChannel),
            },
            Event::ChannelClose(_) => self.end(Down::Remote),
            Event::IceConnectionStateChange(IceConnectionState::Disconnected) => {
                self.end(Down::PathLost);
            }
            other => self.handle_image(other),
        }
    }
}
