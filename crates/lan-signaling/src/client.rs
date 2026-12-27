use std::error::Error;
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Bytes;
use hyper::client::conn::http1::{SendRequest, handshake};
use hyper::header::HOST;
use hyper::{Method, StatusCode};
use hyper_util::rt::TokioIo;
use kkvm_identity::{Identity, PeerId};
use kkvm_net::Interface;
use rustls::pki_types::ServerName;
use rustls::{AlertDescription, ClientConfig};
use tokio::net::{TcpSocket, TcpStream};
use tokio::task::JoinHandle;
use tokio_rustls::TlsConnector;

use crate::{MAX_BODY, PROMPT, Topic, tls};

/// Uma resposta mais rápida que isto veio do próprio sistema, não da rede.
const INSTANT: Duration = Duration::from_millis(100);

/// Por que não deu certo, com o que a pessoa pode fazer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LanError {
    /// O endereço não é da rede escolhida.
    OutsideNetwork,
    /// O próprio sistema impediu o contato.
    Blocked,
    /// Há um computador lá, mas a porta está fechada.
    NotReceiving,
    /// Ninguém respondeu.
    NoAnswer,
    /// Quem respondeu não é o computador escolhido.
    WrongPeer,
    /// Este computador não está pareado com o outro.
    NotPaired,
    /// O outro está ocupado ou desistiu.
    Busy,
    /// A pessoa do outro lado não respondeu a tempo.
    Undecided,
    /// A conexão caiu.
    Interrupted,
    /// A resposta não faz sentido.
    Protocol,
}

impl std::fmt::Display for LanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::OutsideNetwork => {
                "Esse endereço não está na rede escolhida. No modo somente rede local, os dois computadores precisam estar na mesma rede."
            }
            Self::Blocked => {
                "O sistema impediu o acesso à rede local. Confira a permissão de rede local deste programa."
            }
            Self::NotReceiving => {
                "O outro computador está na rede, mas não está recebendo. Ative a recepção nele."
            }
            Self::NoAnswer => {
                "Ninguém respondeu. O firewall do outro computador pode estar bloqueando, ou o Wi-Fi pode isolar um aparelho do outro, comum em redes de convidados."
            }
            Self::WrongPeer => {
                "Quem respondeu não é o computador escolhido. Se ele foi reinstalado, pareie de novo."
            }
            Self::NotPaired => "O outro computador não reconhece este. Pareie os dois de novo.",
            Self::Busy => "O outro computador está ocupado.",
            Self::Undecided => "Ninguém respondeu ao pedido no outro computador.",
            Self::Interrupted => "A conexão com o outro computador caiu.",
            Self::Protocol => "O outro computador respondeu algo inesperado. As versões são as mesmas?",
        })
    }
}

impl Error for LanError {}

/// Quem deve estar do outro lado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expect {
    /// Este par, e mais ninguém.
    Peer(PeerId),
    /// Alguém novo. O número de segurança dirá quem é.
    Stranger,
}

/// Contato com quem recebe. Religa sozinho se a conexão ociosa cair, sempre com a mesma chave.
pub struct Client {
    interface: Interface,
    address: SocketAddr,
    config: Arc<ClientConfig>,
    peer: PeerId,
    line: Line,
}

struct Line {
    sender: SendRequest<Full<Bytes>>,
    connection: JoinHandle<Option<LanError>>,
}

impl Drop for Line {
    fn drop(&mut self) {
        self.connection.abort();
    }
}

impl Client {
    /// Conecta e confere quem está do outro lado.
    pub async fn connect(
        interface: &Interface,
        address: SocketAddr,
        me: &Identity,
        expect: Expect,
    ) -> Result<Self, LanError> {
        let pinned = Arc::new(OnceLock::new());
        if let Expect::Peer(peer) = expect {
            let _ = pinned.set(peer);
        }
        // A primeira chave provada passa a ser a única aceita neste contato.
        let accepts = move |peer: &PeerId| pinned.get_or_init(|| *peer) == peer;
        let config = tls::client(me, Arc::new(accepts)).map_err(|_| LanError::Protocol)?;
        let (peer, line) = open(interface, address, &config).await?;
        Ok(Self {
            interface: interface.clone(),
            address,
            config,
            peer,
            line,
        })
    }

    /// Pergunta quem é o computador neste endereço, sem dizer quem pergunta: a conexão termina antes de
    /// este lado mostrar uma chave.
    pub async fn identify(interface: &Interface, address: SocketAddr) -> Result<PeerId, LanError> {
        let seen = Arc::new(OnceLock::new());
        let found = Arc::clone(&seen);
        let accepts = move |peer: &PeerId| {
            let _ = found.set(*peer);
            false
        };
        let config = tls::client(&Identity::ephemeral(), Arc::new(accepts))
            .map_err(|_| LanError::Protocol)?;
        match open(interface, address, &config).await {
            Err(LanError::WrongPeer) => seen.get().copied().ok_or(LanError::Protocol),
            Err(e) => Err(e),
            Ok(_) => Err(LanError::Protocol),
        }
    }

    /// Quem está do outro lado.
    pub fn peer(&self) -> PeerId {
        self.peer
    }

    /// Endereço do outro lado.
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Envia um envelope e espera a resposta. Soltar o [`Client`] desiste, e o outro lado percebe.
    pub async fn ask(&mut self, topic: Topic, envelope: Vec<u8>) -> Result<Vec<u8>, LanError> {
        let request = hyper::Request::builder()
            .method(Method::POST)
            .uri(topic.path())
            .header(HOST, self.address.to_string())
            .body(Full::new(Bytes::from(envelope)))
            .map_err(|_| LanError::Protocol)?;
        tokio::time::timeout(topic.patience() + PROMPT, self.exchange(request))
            .await
            .map_err(|_| LanError::Undecided)?
    }

    async fn exchange(
        &mut self,
        mut request: hyper::Request<Full<Bytes>>,
    ) -> Result<Vec<u8>, LanError> {
        let mut fresh = false;
        let response = loop {
            if self.line.sender.is_closed() {
                self.line = open(&self.interface, self.address, &self.config).await?.1;
                fresh = true;
            }
            match self.line.sender.try_send_request(request).await {
                Ok(response) => break response,
                Err(mut failure) => match failure.take_message() {
                    // Nem começou a sair: a conexão ociosa tinha acabado de cair.
                    Some(unsent) if !fresh => {
                        request = unsent;
                        self.line = open(&self.interface, self.address, &self.config).await?.1;
                        fresh = true;
                    }
                    _ => {
                        return Err(match refusal(failure.error()) {
                            Some(reason) => reason,
                            None => self.line.ending().await,
                        });
                    }
                },
            }
        };
        match response.status() {
            StatusCode::OK => {}
            StatusCode::FORBIDDEN => return Err(LanError::NotPaired),
            StatusCode::CONFLICT | StatusCode::SERVICE_UNAVAILABLE => return Err(LanError::Busy),
            StatusCode::GATEWAY_TIMEOUT => return Err(LanError::Undecided),
            _ => return Err(LanError::Protocol),
        }
        Limited::new(response.into_body(), MAX_BODY)
            .collect()
            .await
            .map(|body| body.to_bytes().to_vec())
            .map_err(|_| LanError::Interrupted)
    }
}

impl Line {
    /// Por que a conexão acabou.
    async fn ending(&mut self) -> LanError {
        match tokio::time::timeout(Duration::from_millis(200), &mut self.connection).await {
            Ok(Ok(Some(reason))) => reason,
            _ => LanError::Interrupted,
        }
    }
}

async fn open(
    interface: &Interface,
    address: SocketAddr,
    config: &Arc<ClientConfig>,
) -> Result<(PeerId, Line), LanError> {
    let stream = dial(interface, address).await?;
    let name = ServerName::IpAddress(address.ip().into());
    let connect = TlsConnector::from(Arc::clone(config)).connect(name, stream);
    let stream = tokio::time::timeout(PROMPT, connect)
        .await
        .map_err(|_| LanError::NoAnswer)?
        .map_err(|e| refusal(&e).unwrap_or(LanError::Interrupted))?;
    let session = stream.get_ref().1;
    let peer = tls::peer_of(session.peer_certificates(), session.alpn_protocol())
        .ok_or(LanError::Protocol)?;
    let (sender, connection) = handshake(TokioIo::new(stream))
        .await
        .map_err(|_| LanError::Interrupted)?;
    let connection = tokio::spawn(async move { connection.await.err().and_then(|e| refusal(&e)) });
    Ok((peer, Line { sender, connection }))
}

async fn dial(interface: &Interface, address: SocketAddr) -> Result<TcpStream, LanError> {
    if !interface.fence().allows(address) {
        return Err(LanError::OutsideNetwork);
    }
    let socket = interface
        .dial(address.ip())
        .map_err(|_| LanError::OutsideNetwork)?;
    let start = Instant::now();
    let connect = TcpSocket::from_std_stream(socket).connect(address);
    let stream = tokio::time::timeout(PROMPT, connect)
        .await
        .map_err(|_| LanError::NoAnswer)?
        .map_err(|e| match e.kind() {
            io::ErrorKind::ConnectionRefused => LanError::NotReceiving,
            io::ErrorKind::PermissionDenied => LanError::Blocked,
            io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted => {
                LanError::Interrupted
            }
            // Sem a permissão de rede local, o macOS diz na hora que não há caminho. Quando o outro
            // computador está desligado, o mesmo erro leva segundos.
            io::ErrorKind::HostUnreachable
                if cfg!(target_os = "macos") && start.elapsed() < INSTANT =>
            {
                LanError::Blocked
            }
            _ => LanError::NoAnswer,
        })?;
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

/// Uma falha de TLS diz se foi este lado que recusou a chave ou se foi o outro.
fn refusal(error: &(dyn Error + 'static)) -> Option<LanError> {
    let mut next = Some(error);
    while let Some(error) = next {
        if let Some(tls) = error.downcast_ref::<rustls::Error>() {
            return Some(match tls {
                rustls::Error::InvalidCertificate(_) => LanError::WrongPeer,
                rustls::Error::AlertReceived(AlertDescription::AccessDenied) => LanError::NotPaired,
                _ => LanError::Protocol,
            });
        }
        // O `source` de um `io::Error` pula o erro que ele embrulha.
        next = match error
            .downcast_ref::<io::Error>()
            .and_then(io::Error::get_ref)
        {
            Some(inner) => Some(inner),
            None => error.source(),
        };
    }
    None
}
