//! Um servidor TURN neste computador, sobre soquetes de verdade, com os defeitos que os ensaios pedem.
//!
//! O protocolo é da `turn-server-proto`, dos mesmos autores da biblioteca que o programa usa. Uma leitura
//! errada da norma nas duas não apareceria aqui: isso fica para o laboratório com o `coturn`.
// Cada ensaio usa uma parte.
#![allow(dead_code)]

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use kkvm_net::{RelayAccess, RelayTransport};
use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair, KeyUsagePurpose,
};
use rustls::ServerConfig;
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, split};
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::sleep_until;
use tokio_rustls::TlsAcceptor;
use turn_server_proto::api::{SocketAllocateError, Transmit, TurnServerApi, TurnServerPollRet};
use turn_server_proto::server::TurnServer;
use turn_server_proto::types::{Instant as Clock, TransportType};

const USER: &str = "pessoa";
const PASSWORD: &str = "senha de ensaio";

/// Credencial que a estação aceita, para estes endereços.
pub fn access(urls: impl IntoIterator<Item = String>) -> RelayAccess {
    RelayAccess {
        urls: urls.into_iter().collect(),
        username: USER.into(),
        credential: PASSWORD.into(),
        valid_for: Duration::from_secs(3_600),
        max_bits_per_second: 20_000_000,
        max_packets_per_second: 4_000,
        authorities: Vec::new(),
    }
}

/// Quem assina os certificados dos ensaios.
pub struct Authority(CertifiedIssuer<'static, KeyPair>);

impl Authority {
    pub fn new() -> Self {
        let mut params = params("Autoridade de ensaio", Vec::new());
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        let key = KeyPair::generate().expect("chave");
        Self(CertifiedIssuer::self_signed(params, key).expect("autoridade"))
    }

    pub fn der(&self) -> Vec<u8> {
        self.0.der().to_vec()
    }

    /// Um servidor TLS com um certificado deste nome.
    pub fn serve(&self, name: &str) -> TlsAcceptor {
        let mut params = params(name, vec![name.to_owned()]);
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        params.use_authority_key_identifier_extension = true;
        let key = KeyPair::generate().expect("chave");
        let cert = params.signed_by(&key, &self.0).expect("certificado");
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der()));
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("versões")
            .with_no_client_auth()
            .with_single_cert(vec![cert.der().clone()], key)
            .expect("servidor");
        TlsAcceptor::from(Arc::new(config))
    }
}

/// Um prazo curto, porque há sistemas que recusam certificados de muitos anos.
fn params(name: &str, names: Vec<String>) -> CertificateParams {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).expect("hora");
    let day = Duration::from_secs(24 * 3_600);
    let epoch = rcgen::date_time_ymd(1970, 1, 1);
    let mut params = CertificateParams::new(names).expect("nome");
    params.not_before = epoch + (now - day);
    params.not_after = epoch + (now + 30 * day);
    params.distinguished_name.push(DnType::CommonName, name);
    params
}

/// O que a estação conta, e o que ela faz de errado.
#[derive(Default)]
struct Shared {
    open: AtomicUsize,
    total: AtomicUsize,
    full: AtomicBool,
    frozen: AtomicBool,
    unanswered: tokio::sync::Notify,
}

pub struct Station {
    pub at: SocketAddr,
    via: RelayTransport,
    shared: Arc<Shared>,
    task: AbortHandle,
}

impl Station {
    pub async fn udp() -> Self {
        let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("soquete"));
        let at = socket.local_addr().expect("endereço");
        let (to, inbox) = unbounded_channel();
        let mut tasks = JoinSet::new();
        tasks.spawn(listen(socket.clone(), to.clone(), Input::Client));
        let exit = Exit::Udp(socket);
        Self::start(at, RelayTransport::Udp, exit, to, inbox, tasks)
    }

    pub async fn tcp() -> Self {
        Self::stream(RelayTransport::Tcp, None).await
    }

    pub async fn tls(tls: TlsAcceptor) -> Self {
        Self::stream(RelayTransport::Tls, Some(tls)).await
    }

    async fn stream(via: RelayTransport, tls: Option<TlsAcceptor>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("soquete");
        let at = listener.local_addr().expect("endereço");
        let (to, inbox) = unbounded_channel();
        let mut tasks = JoinSet::new();
        tasks.spawn(accept(listener, tls, to.clone()));
        let exit = Exit::Stream(HashMap::new());
        Self::start(at, via, exit, to, inbox, tasks)
    }

    fn start(
        at: SocketAddr,
        via: RelayTransport,
        exit: Exit,
        to: UnboundedSender<Input>,
        inbox: UnboundedReceiver<Input>,
        tasks: JoinSet<()>,
    ) -> Self {
        let shared = Arc::new(Shared::default());
        let desk = Desk {
            at,
            exit,
            to,
            tasks,
            relays: HashMap::new(),
            shared: shared.clone(),
        };
        let task = tokio::spawn(desk.run(inbox)).abort_handle();
        Self {
            at,
            via,
            shared,
            task,
        }
    }

    pub fn url(&self) -> String {
        match self.via {
            RelayTransport::Udp => format!("turn:{}?transport=udp", self.at),
            RelayTransport::Tcp => format!("turn:{}?transport=tcp", self.at),
            RelayTransport::Tls => format!("turns:localhost:{}?transport=tcp", self.at.port()),
        }
    }

    /// Reservas que ainda existem, e quantas já houve.
    pub fn reservations(&self) -> (usize, usize) {
        let Shared { open, total, .. } = &*self.shared;
        (open.load(SeqCst), total.load(SeqCst))
    }

    /// Passa a recusar reservas por falta de lugar.
    pub fn fill(&self) {
        self.shared.full.store(true, SeqCst);
    }

    /// Para de responder, sem fechar nada. É o que se vê quando o computador do servidor cai.
    pub fn freeze(&self) {
        self.shared.frozen.store(true, SeqCst);
    }

    /// A primeira consulta de presença que a estação deixou sem resposta.
    pub async fn unanswered(&self) {
        self.shared.unanswered.notified().await;
    }

    /// Fecha tudo. É o que se vê quando só o programa do servidor cai.
    pub fn kill(&self) {
        self.task.abort();
    }
}

impl Drop for Station {
    fn drop(&mut self) {
        self.kill();
    }
}

enum Input {
    /// Um cliente conectou.
    Joined(SocketAddr, UnboundedSender<Vec<u8>>),
    /// Chegou algo de um cliente. Sem nenhum byte, a conexão dele terminou.
    Client(SocketAddr, SocketAddr, Vec<u8>),
    /// Chegou algo a um endereço reservado.
    Relayed(SocketAddr, SocketAddr, Vec<u8>),
}

/// Por onde responder aos clientes.
enum Exit {
    Udp(Arc<UdpSocket>),
    Stream(HashMap<SocketAddr, UnboundedSender<Vec<u8>>>),
}

/// Lê um soquete UDP até ele fechar.
async fn listen(
    socket: Arc<UdpSocket>,
    to: UnboundedSender<Input>,
    input: fn(SocketAddr, SocketAddr, Vec<u8>) -> Input,
) {
    let at = socket.local_addr().expect("endereço");
    let mut buffer = [0; 2048];
    loop {
        // No Windows, o aviso de uma porta fechada chega como erro de leitura. O soquete segue bom.
        if let Ok((size, from)) = socket.recv_from(&mut buffer).await {
            let _ = to.send(input(at, from, buffer[..size].to_vec()));
        }
    }
}

async fn accept(listener: TcpListener, tls: Option<TlsAcceptor>, to: UnboundedSender<Input>) {
    let at = listener.local_addr().expect("endereço");
    // Se a estação morre, as conexões morrem com ela.
    let mut talks = JoinSet::new();
    while let Ok((stream, from)) = listener.accept().await {
        stream.set_nodelay(true).expect("opção");
        let (to, tls) = (to.clone(), tls.clone());
        talks.spawn(async move {
            match tls {
                Some(tls) => {
                    if let Ok(stream) = tls.accept(stream).await {
                        talk(stream, at, from, to).await;
                    }
                }
                None => talk(stream, at, from, to).await,
            }
        });
    }
}

async fn talk(
    stream: impl AsyncRead + AsyncWrite,
    at: SocketAddr,
    from: SocketAddr,
    to: UnboundedSender<Input>,
) {
    let (mut reader, mut writer) = split(stream);
    let (out, mut outbox) = unbounded_channel::<Vec<u8>>();
    let _ = to.send(Input::Joined(from, out));
    let read = async {
        while let Ok(message) = read_message(&mut reader).await {
            let _ = to.send(Input::Client(at, from, message));
        }
    };
    let write = async {
        while let Some(message) = outbox.recv().await {
            // Dois pedaços: quem lê precisa saber juntá-los.
            let (one, two) = message.split_at(message.len() / 2);
            for part in [one, two] {
                if writer.write_all(part).await.is_err() || writer.flush().await.is_err() {
                    return;
                }
            }
        }
    };
    tokio::select! {
        () = read => {}
        () = write => {}
    }
    let _ = to.send(Input::Client(at, from, Vec::new()));
}

/// Uma mensagem STUN ou os dados de um canal, com o enchimento.
async fn read_message(reader: &mut (impl AsyncRead + Unpin)) -> std::io::Result<Vec<u8>> {
    let mut message = vec![0; 4];
    reader.read_exact(&mut message).await?;
    let size = usize::from(u16::from_be_bytes([message[2], message[3]]));
    let size = match message[0] {
        0..64 => 20 + size,
        _ => 4 + size.next_multiple_of(4),
    };
    message.resize(size, 0);
    reader.read_exact(&mut message[4..]).await?;
    Ok(message)
}

/// O servidor em si. Tudo passa por uma tarefa só.
struct Desk {
    at: SocketAddr,
    exit: Exit,
    to: UnboundedSender<Input>,
    tasks: JoinSet<()>,
    relays: HashMap<SocketAddr, (Arc<UdpSocket>, AbortHandle)>,
    shared: Arc<Shared>,
}

impl Desk {
    async fn run(mut self, mut inbox: UnboundedReceiver<Input>) {
        let transport = match self.exit {
            Exit::Udp(_) => TransportType::Udp,
            Exit::Stream(_) => TransportType::Tcp,
        };
        let mut server = TurnServer::new(transport, self.at, "ensaio".into());
        server.add_user(USER.into(), PASSWORD.into());
        let start = Instant::now();
        let clock = || Clock::from_nanos(start.elapsed().as_nanos() as i64);
        loop {
            while let Some(message) = server.poll_transmit(clock()) {
                self.send(message).await;
            }
            let wake = match server.poll(clock()) {
                TurnServerPollRet::AllocateSocket {
                    transport,
                    listen_addr,
                    client_addr,
                    allocation_transport,
                    family,
                } => {
                    let socket = self.reserve().await;
                    server.allocated_socket(
                        transport,
                        listen_addr,
                        client_addr,
                        allocation_transport,
                        family,
                        socket,
                        clock(),
                    );
                    continue;
                }
                TurnServerPollRet::SocketClose { listen_addr, .. } => {
                    if let Some((_, reading)) = self.relays.remove(&listen_addr) {
                        reading.abort();
                        self.shared.open.fetch_sub(1, SeqCst);
                    }
                    continue;
                }
                TurnServerPollRet::TcpClose { remote_addr, .. } => {
                    if let Exit::Stream(clients) = &mut self.exit {
                        clients.remove(&remote_addr);
                    }
                    continue;
                }
                TurnServerPollRet::TcpConnect { .. } => unreachable!("só há reservas UDP"),
                TurnServerPollRet::WaitUntil(at) => at,
            };
            let wake = start + Duration::from_nanos(wake.as_nanos() as u64);
            let input = tokio::select! {
                input = inbox.recv() => input.expect("esta tarefa guarda um lado"),
                () = sleep_until(wake.into()) => continue,
            };
            if self.shared.frozen.load(SeqCst) {
                use turn_client_proto::types::stun::message::{BINDING, Message, MessageClass};
                // A conexão TCP pendente precisa ficar aberta. Descartar
                // o canal de escrita aqui transformaria silêncio em recusa.
                if matches!(self.exit, Exit::Stream(_)) {
                    std::future::pending::<()>().await;
                }
                if let Input::Client(_, _, bytes) = input
                    && let Ok(probe) = Message::from_bytes(&bytes)
                    && probe.has_class(MessageClass::Request)
                    && probe.has_method(BINDING)
                {
                    self.shared.unanswered.notify_one();
                }
                continue;
            }
            let message = match input {
                Input::Joined(from, out) => {
                    if let Exit::Stream(clients) = &mut self.exit {
                        clients.insert(from, out);
                    }
                    continue;
                }
                Input::Client(at, from, bytes) => Transmit::new(bytes, transport, from, at),
                Input::Relayed(at, from, bytes) => {
                    Transmit::new(bytes, TransportType::Udp, from, at)
                }
            };
            if let Some(reply) = server.recv(message, clock()) {
                self.send(reply.build()).await;
            }
        }
    }

    async fn reserve(&mut self) -> Result<SocketAddr, SocketAllocateError> {
        if self.shared.full.load(SeqCst) {
            return Err(SocketAllocateError::InsufficientCapacity);
        }
        let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("soquete"));
        let at = socket.local_addr().expect("endereço");
        let reading = listen(socket.clone(), self.to.clone(), Input::Relayed);
        let reading = self.tasks.spawn(reading);
        self.relays.insert(at, (socket, reading));
        self.shared.open.fetch_add(1, SeqCst);
        self.shared.total.fetch_add(1, SeqCst);
        Ok(at)
    }

    async fn send(&mut self, message: Transmit<Vec<u8>>) {
        if message.from != self.at {
            if let Some((socket, _)) = self.relays.get(&message.from) {
                let _ = socket.send_to(&message.data, message.to).await;
            }
            return;
        }
        match &self.exit {
            Exit::Udp(socket) => {
                let _ = socket.send_to(&message.data, message.to).await;
            }
            Exit::Stream(clients) => {
                if let Some(client) = clients.get(&message.to) {
                    let _ = client.send(message.data);
                }
            }
        }
    }
}
