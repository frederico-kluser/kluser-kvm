use std::collections::HashSet;
use std::convert::Infallible;
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::header::{CACHE_CONTROL, CONNECTION};
use hyper::service::service_fn;
use hyper::{Method, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use kkvm_identity::{Identity, PeerId};
use kkvm_net::Interface;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, mpsc, oneshot};
use tokio::task::JoinSet;
use tokio_rustls::TlsAcceptor;

use crate::{MAX_BODY, PROMPT, Topic, tls};

/// Conexões atendidas ao mesmo tempo.
const CONNECTIONS: usize = 8;

/// Conexões novas aceitas de uma vez, e quantas voltam a caber por segundo. Acima disso, esperam.
const BURST: u32 = 20;
const PER_SECOND: u32 = 2;

/// Tempo para o outro lado ler uma recusa.
const DRAIN: Duration = Duration::from_millis(300);

/// Quem pode falar com este computador agora. Pode mudar enquanto a porta está aberta.
#[derive(Clone, Default)]
pub struct Admission(Arc<Mutex<Rules>>);

#[derive(Default)]
struct Rules {
    peers: HashSet<PeerId>,
    strangers: bool,
}

impl Admission {
    /// Só estes pares.
    pub fn only(peers: impl IntoIterator<Item = PeerId>) -> Self {
        let admission = Self::default();
        admission.set_peers(peers);
        admission
    }

    /// Troca a lista de pares.
    pub fn set_peers(&self, peers: impl IntoIterator<Item = PeerId>) {
        self.rules().peers = peers.into_iter().collect();
    }

    /// Permite ou não que alguém ainda não pareado comece um pareamento.
    pub fn set_pairing(&self, open: bool) {
        self.rules().strangers = open;
    }

    fn rules(&self) -> std::sync::MutexGuard<'_, Rules> {
        // Nada entra em pânico com a trava presa, e as regras são válidas em qualquer estado.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn connects(&self, peer: &PeerId) -> bool {
        let rules = self.rules();
        rules.strangers || rules.peers.contains(peer)
    }

    fn allows(&self, peer: &PeerId, topic: Topic) -> bool {
        let rules = self.rules();
        if topic.for_strangers() {
            rules.strangers
        } else {
            rules.peers.contains(peer)
        }
    }
}

/// Pedido de outra instalação. `from` foi provado pelo TLS.
#[derive(Debug)]
pub struct Request {
    /// Quem pede.
    pub from: PeerId,
    /// De onde.
    pub address: SocketAddr,
    /// Assunto.
    pub topic: Topic,
    /// Envelope, ainda não conferido.
    pub body: Vec<u8>,
    /// Por onde responder. Soltar sem responder devolve “ocupado”.
    pub reply: Reply,
}

/// Resposta pendente.
#[derive(Debug)]
pub struct Reply(oneshot::Sender<Vec<u8>>);

impl Reply {
    /// Responde.
    pub fn send(self, body: Vec<u8>) {
        let _ = self.0.send(body);
    }

    /// Termina quando quem pediu desiste ou perde a conexão.
    pub async fn abandoned(&mut self) {
        self.0.closed().await;
    }
}

/// Porta aberta em uma interface. Soltar fecha a porta e todas as conexões.
pub struct Host {
    requests: mpsc::Receiver<Request>,
    addresses: Vec<SocketAddr>,
    _tasks: JoinSet<()>,
}

struct Shared {
    acceptor: TlsAcceptor,
    interface: Interface,
    admission: Admission,
    requests: mpsc::Sender<Request>,
    slots: Arc<Semaphore>,
}

impl Host {
    /// Abre a porta em cada endereço da interface. Se `port` estiver ocupada, usa uma livre.
    pub fn open(
        interface: &Interface,
        port: u16,
        me: &Identity,
        admission: Admission,
    ) -> io::Result<Self> {
        let rules = admission.clone();
        let config = tls::server(me, Arc::new(move |peer| rules.connects(peer)))
            .map_err(io::Error::other)?;
        let (sender, requests) = mpsc::channel(CONNECTIONS);
        let shared = Arc::new(Shared {
            acceptor: config.into(),
            interface: interface.clone(),
            admission,
            requests: sender,
            slots: Arc::new(Semaphore::new(CONNECTIONS)),
        });
        let mut tasks = JoinSet::new();
        let mut addresses = Vec::new();
        for listener in listeners(interface, port)? {
            addresses.push(listener.local_addr()?);
            tasks.spawn(accept(listener, Arc::clone(&shared)));
        }
        if addresses.is_empty() {
            return Err(io::ErrorKind::AddrNotAvailable.into());
        }
        Ok(Self {
            requests,
            addresses,
            _tasks: tasks,
        })
    }

    /// Endereços em que a porta está aberta.
    pub fn addresses(&self) -> &[SocketAddr] {
        &self.addresses
    }

    /// Próximo pedido. Pode ser cancelada sem perder nada.
    pub async fn next(&mut self) -> Option<Request> {
        self.requests.recv().await
    }
}

/// Um soquete por endereço da interface, todos na mesma porta.
fn listeners(interface: &Interface, port: u16) -> io::Result<Vec<TcpListener>> {
    let mut port = port;
    for _ in 0..8 {
        match listeners_at(interface, port) {
            Err(e) if is_taken(&e) => port = 0,
            other => return other,
        }
    }
    Err(io::ErrorKind::AddrInUse.into())
}

/// No Windows, uma porta reservada pelo sistema aparece como falta de permissão.
fn is_taken(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied
    )
}

fn listeners_at(interface: &Interface, mut port: u16) -> io::Result<Vec<TcpListener>> {
    let mut listeners = Vec::new();
    for subnet in &interface.subnets {
        let listener = TcpListener::from_std(interface.listen(subnet.address, port)?)?;
        port = listener.local_addr()?.port();
        listeners.push(listener);
    }
    Ok(listeners)
}

async fn accept(listener: TcpListener, shared: Arc<Shared>) {
    let mut connections = JoinSet::new();
    let mut allowance = BURST;
    let mut refilled = Instant::now();
    loop {
        // Limita o ritmo de conexões novas, venham de quem vierem.
        let earned = refilled.elapsed().as_secs() as u32 * PER_SECOND;
        if earned > 0 {
            allowance = (allowance + earned).min(BURST);
            refilled = Instant::now();
        }
        if allowance == 0 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            continue;
        }
        let Ok(slot) = Arc::clone(&shared.slots).acquire_owned().await else {
            return;
        };
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, from)) => {
                    allowance -= 1;
                    if !shared.interface.fence().allows(from) {
                        continue;
                    }
                    let shared = Arc::clone(&shared);
                    connections.spawn(async move {
                        serve(stream, from, &shared).await;
                        drop(slot);
                    });
                }
                // Falta de descritores, por exemplo. Tentar de novo na hora giraria em falso.
                Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
            },
            Some(_) = connections.join_next() => {}
        }
    }
}

async fn serve(stream: TcpStream, from: SocketAddr, shared: &Arc<Shared>) {
    let _ = stream.set_nodelay(true);
    // A resposta também não atravessa roteadores.
    let _ = if from.is_ipv4() {
        socket2::SockRef::from(&stream).set_ttl_v4(1)
    } else {
        socket2::SockRef::from(&stream).set_unicast_hops_v6(1)
    };
    let handshake = shared.acceptor.accept(stream).into_fallible();
    let stream = match tokio::time::timeout(PROMPT, handshake).await {
        Ok(Ok(stream)) => stream,
        Ok(Err((_, stream))) => return drain(stream).await,
        Err(_) => return,
    };
    let session = stream.get_ref().1;
    let Some(peer) = tls::peer_of(session.peer_certificates(), session.alpn_protocol()) else {
        return;
    };
    let service = service_fn(|request| async move {
        Ok::<_, Infallible>(match answer(request, peer, from, shared).await {
            Ok(body) => response(StatusCode::OK, body),
            Err(status) => response(status, Vec::new()),
        })
    });
    let _ = hyper::server::conn::http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(PROMPT * 6)
        .max_buf_size(MAX_BODY)
        .max_headers(16)
        .serve_connection(TokioIo::new(stream), service)
        .await;
}

/// Fechar com dados por ler faria o sistema descartar o aviso de recusa antes de o outro lado o ver.
async fn drain(mut stream: TcpStream) {
    let mut rest = [0; 1024];
    let emptying = async {
        let _ = stream.shutdown().await;
        while stream.read(&mut rest).await.is_ok_and(|n| n > 0) {}
    };
    let _ = tokio::time::timeout(DRAIN, emptying).await;
}

async fn answer(
    request: hyper::Request<Incoming>,
    from: PeerId,
    address: SocketAddr,
    shared: &Shared,
) -> Result<Vec<u8>, StatusCode> {
    let topic = Topic::ALL
        .into_iter()
        .find(|t| t.path() == request.uri().path())
        .ok_or(StatusCode::NOT_FOUND)?;
    if request.method() != Method::POST {
        return Err(StatusCode::METHOD_NOT_ALLOWED);
    }
    if !shared.admission.allows(&from, topic) {
        return Err(StatusCode::FORBIDDEN);
    }
    let body = Limited::new(request.into_body(), MAX_BODY).collect();
    let body = tokio::time::timeout(PROMPT, body)
        .await
        .map_err(|_| StatusCode::REQUEST_TIMEOUT)?
        .map_err(|_| StatusCode::PAYLOAD_TOO_LARGE)?
        .to_bytes()
        .to_vec();
    let (reply, answer) = oneshot::channel();
    shared
        .requests
        .try_send(Request {
            from,
            address,
            topic,
            body,
            reply: Reply(reply),
        })
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    tokio::time::timeout(topic.patience(), answer)
        .await
        .map_err(|_| StatusCode::GATEWAY_TIMEOUT)?
        .map_err(|_| StatusCode::CONFLICT)
}

fn response(status: StatusCode, body: Vec<u8>) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::new(Bytes::from(body)));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(
        CACHE_CONTROL,
        hyper::header::HeaderValue::from_static("no-store"),
    );
    if !status.is_success() {
        headers.insert(CONNECTION, hyper::header::HeaderValue::from_static("close"));
    }
    response
}
