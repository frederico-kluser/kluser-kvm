//! O fio até o relay: UDP, TCP ou TLS, sempre em mensagens inteiras.

use std::future::poll_fn;
use std::io::{self, ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr};
use std::ops::Range;
use std::sync::Arc;
use std::task::{Context, Poll, ready};
use std::time::Instant;

use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, ClientConnection};
use rustls_platform_verifier::Verifier;
use socket2::SockRef;
use tokio::io::ReadBuf;
use tokio::net::{TcpSocket, TcpStream, UdpSocket};
use tokio::time::timeout_at;

use crate::{Interface, RelayTransport, Trouble};

/// Lido do sistema de cada vez.
const READ: usize = 16 * 1024;

/// Espaço de envio no sistema. Mais do que isso só atrasaria as teclas atrás da imagem.
const SEND_BUFFER: usize = 128 * 1024;

/// Bytes à espera do sistema a partir dos quais um pacote é descartado, como faria uma rede cheia. A imagem
/// cede primeiro.
const IMAGE_BACKLOG: usize = 64 * 1024;
const BACKLOG: usize = 256 * 1024;

/// Por onde e até onde.
pub(crate) struct Way<'a> {
    pub card: &'a Interface,
    pub from: IpAddr,
    pub to: SocketAddr,
    pub via: RelayTransport,
    /// Nome que o certificado precisa ter.
    pub host: &'a str,
    pub authorities: &'a [Vec<u8>],
}

pub(crate) enum Line {
    Udp {
        socket: UdpSocket,
        buffer: Box<[u8; 2048]>,
    },
    Stream(Box<Stream>),
}

impl Line {
    pub async fn open(way: &Way<'_>, until: Instant) -> Result<Self, Trouble> {
        let opening = async {
            match way.via {
                RelayTransport::Udp => {
                    let socket = UdpSocket::from_std(way.card.far_udp(way.from)?)?;
                    // Só o relay é ouvido, e o sistema avisa quando ele não está mais lá.
                    socket.connect(way.to).await?;
                    Ok(Self::Udp {
                        socket,
                        buffer: Box::new([0; 2048]),
                    })
                }
                RelayTransport::Tcp | RelayTransport::Tls => {
                    let socket = way.card.far_tcp(way.from)?;
                    tune(&SockRef::from(&socket));
                    let socket = TcpSocket::from_std_stream(socket);
                    Ok(Self::Stream(Box::new(Stream::new(
                        socket.connect(way.to).await?,
                    ))))
                }
            }
        };
        let opened: io::Result<Self> = match timeout_at(until.into(), opening).await {
            Ok(opened) => opened,
            Err(_) => return Err(Trouble::Silent),
        };
        match opened.map_err(|_| Trouble::Silent)? {
            Self::Stream(stream) if way.via == RelayTransport::Tls => {
                let stream = stream.secure(way.host, way.authorities, until).await?;
                Ok(Self::Stream(Box::new(stream)))
            }
            line => Ok(line),
        }
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        match self {
            Self::Udp { socket, .. } => socket.local_addr(),
            Self::Stream(stream) => stream.socket.local_addr(),
        }
    }

    /// Próxima mensagem inteira. O lugar dela em [`Line::bytes`] vale até a próxima chamada.
    pub fn poll_receive(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<Range<usize>>> {
        match self {
            Self::Udp { socket, buffer } => {
                let mut buffer = ReadBuf::new(&mut buffer[..]);
                ready!(socket.poll_recv(cx, &mut buffer))?;
                Poll::Ready(Ok(0..buffer.filled().len()))
            }
            Self::Stream(stream) => stream.poll_receive(cx),
        }
    }

    pub async fn receive(&mut self) -> io::Result<Range<usize>> {
        poll_fn(|cx| self.poll_receive(cx)).await
    }

    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Udp { buffer, .. } => &buffer[..],
            Self::Stream(stream) => &stream.inbox,
        }
    }

    /// Envia uma mensagem inteira, ou a descarta se não couber. O erro é do fio, e não da mensagem.
    pub fn send(&mut self, message: &[u8], image: bool) -> io::Result<()> {
        match self {
            Self::Udp { socket, .. } => match SockRef::from(&*socket).send(message) {
                Err(e) if is_refusal(&e) => Err(e),
                // Sem espaço ou sem rota, o pacote se perde como em qualquer rede.
                _ => Ok(()),
            },
            Self::Stream(stream) => stream.send(message, image),
        }
    }
}

/// O sistema avisou que ninguém escuta do outro lado.
pub(crate) fn is_refusal(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        ErrorKind::ConnectionRefused | ErrorKind::ConnectionReset
    )
}

/// Prefere atraso baixo a vazão. Uma opção que falte só deixa o caminho um pouco pior.
fn tune(socket: &SockRef<'_>) {
    let _ = socket.set_tcp_nodelay(true);
    let _ = socket.set_send_buffer_size(SEND_BUFFER);
    #[cfg(target_os = "linux")]
    let _ = socket.set_tcp_notsent_lowat(32 * 1024);
}

/// Uma conexão TCP, com ou sem TLS.
pub(crate) struct Stream {
    socket: TcpStream,
    tls: Option<ClientConnection>,
    /// O que chegou, já aberto. Antes de `read` já foi entregue.
    inbox: Vec<u8>,
    read: usize,
    /// O que falta entregar ao sistema, já cifrado. Antes de `written` já foi.
    outbox: Vec<u8>,
    written: usize,
}

/// Tamanho da mensagem que começa aqui, com o enchimento. `None` se ainda não dá para saber.
fn message_size(bytes: &[u8]) -> io::Result<Option<usize>> {
    let &[first, _, high, low, ..] = bytes else {
        return Ok(None);
    };
    let size = usize::from(u16::from_be_bytes([high, low]));
    match first >> 6 {
        // STUN.
        0 => Ok(Some(20 + size)),
        // Dados em um canal, em múltiplos de quatro bytes.
        1 => Ok(Some(4 + size.next_multiple_of(4))),
        _ => Err(ErrorKind::InvalidData.into()),
    }
}

/// Lê de um soquete do tokio sem esperar.
struct Ready<'a>(&'a TcpStream);

impl Read for Ready<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.try_read(buffer)
    }
}

impl Stream {
    fn new(socket: TcpStream) -> Self {
        Self {
            socket,
            tls: None,
            inbox: Vec::new(),
            read: 0,
            outbox: Vec::new(),
            written: 0,
        }
    }

    /// Faz o aperto de mão em outra thread: conferir um certificado pode levar o sistema a consultar a rede.
    async fn secure(
        self,
        host: &str,
        authorities: &[Vec<u8>],
        until: Instant,
    ) -> Result<Self, Trouble> {
        let name = ServerName::try_from(host.to_owned()).map_err(|_| Trouble::Unusable)?;
        let roots: Vec<_> = authorities
            .iter()
            .cloned()
            .map(CertificateDer::from)
            .collect();
        let socket = self.socket.into_std().map_err(|_| Trouble::Silent)?;
        let work = tokio::task::spawn_blocking(move || handshake(socket, name, roots, until));
        let (socket, tls) = match timeout_at(until.into(), work).await {
            Ok(Ok(done)) => done?,
            Ok(Err(_)) => return Err(Trouble::Refused),
            Err(_) => return Err(Trouble::Silent),
        };
        let mut stream = Self::new(TcpStream::from_std(socket).map_err(|_| Trouble::Silent)?);
        stream.tls = Some(tls);
        // O que tiver vindo junto com o fim do aperto de mão.
        stream.decrypt().map_err(|_| Trouble::Refused)?;
        Ok(stream)
    }

    fn poll_receive(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<Range<usize>>> {
        while self.written < self.outbox.len() {
            if self.socket.poll_write_ready(cx)?.is_pending() {
                break;
            }
            self.push()?;
        }
        loop {
            let waiting = &self.inbox[self.read..];
            if let Some(size) = message_size(waiting)?
                && waiting.len() >= size
            {
                let start = self.read;
                self.read += size;
                return Poll::Ready(Ok(start..self.read));
            }
            ready!(self.socket.poll_read_ready(cx))?;
            match self.fill() {
                Ok(0) => return Poll::Ready(Err(ErrorKind::UnexpectedEof.into())),
                Err(e) if e.kind() != ErrorKind::WouldBlock => return Poll::Ready(Err(e)),
                _ => {}
            }
        }
    }

    /// Lê do sistema o que houver. Zero é o fim da conexão.
    fn fill(&mut self) -> io::Result<usize> {
        self.inbox.drain(..self.read);
        self.read = 0;
        let Some(tls) = &mut self.tls else {
            self.inbox.reserve(READ);
            return self.socket.try_read_buf(&mut self.inbox);
        };
        let size = tls.read_tls(&mut Ready(&self.socket))?;
        let closed = self.decrypt()?;
        Ok(if closed { 0 } else { size })
    }

    /// Abre o que o TLS já recebeu. Devolve se o relay encerrou a conexão.
    fn decrypt(&mut self) -> io::Result<bool> {
        let Some(tls) = &mut self.tls else {
            return Ok(false);
        };
        let state = tls
            .process_new_packets()
            .map_err(|e| io::Error::new(ErrorKind::InvalidData, e))?;
        let start = self.inbox.len();
        self.inbox
            .resize(start + state.plaintext_bytes_to_read(), 0);
        tls.reader().read_exact(&mut self.inbox[start..])?;
        // O próprio TLS pode ter algo a responder, como a troca de uma chave.
        self.encrypt()?;
        Ok(state.peer_has_closed())
    }

    fn send(&mut self, message: &[u8], image: bool) -> io::Result<()> {
        let waiting = self.outbox.len() - self.written;
        let limit = if image { IMAGE_BACKLOG } else { BACKLOG };
        if waiting + message.len() > limit {
            return Ok(());
        }
        match &mut self.tls {
            Some(tls) => {
                tls.writer().write_all(message)?;
                self.encrypt()
            }
            None => {
                self.outbox.extend_from_slice(message);
                self.push()
            }
        }
    }

    /// Cifra o que falta e entrega ao sistema.
    fn encrypt(&mut self) -> io::Result<()> {
        if let Some(tls) = &mut self.tls {
            while tls.wants_write() {
                tls.write_tls(&mut self.outbox)?;
            }
        }
        self.push()
    }

    /// Entrega ao sistema o que couber. O resto espera em [`Stream::poll_receive`].
    fn push(&mut self) -> io::Result<()> {
        while self.written < self.outbox.len() {
            match self.socket.try_write(&self.outbox[self.written..]) {
                Ok(size) => self.written += size,
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
        }
        if self.written == self.outbox.len() || self.written > BACKLOG {
            self.outbox.drain(..self.written);
            self.written = 0;
        }
        Ok(())
    }
}

/// Aperto de mão em um soquete que bloqueia, com prazo.
///
/// Quem confere o certificado é o sistema, com o nome que veio no endereço do relay. Não há como pular.
fn handshake(
    mut socket: std::net::TcpStream,
    name: ServerName<'static>,
    roots: Vec<CertificateDer<'static>>,
    until: Instant,
) -> Result<(std::net::TcpStream, ClientConnection), Trouble> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let verifier = if roots.is_empty() {
        Verifier::new(provider.clone())
    } else {
        Verifier::new_with_extra_roots(roots, provider.clone())
    };
    let verifier = verifier.map_err(|_| Trouble::Certificate)?;
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|_| Trouble::Refused)?
        // O nome assusta, mas é só como o rustls recebe um verificador que não é o dele.
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();
    let mut tls = ClientConnection::new(Arc::new(config), name).map_err(|_| Trouble::Refused)?;

    let left = until.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(Trouble::Silent);
    }
    let prepare = |socket: &std::net::TcpStream| {
        socket.set_nonblocking(false)?;
        socket.set_read_timeout(Some(left))?;
        socket.set_write_timeout(Some(left))
    };
    prepare(&socket).map_err(|_| Trouble::Silent)?;
    tls.complete_io(&mut socket).map_err(|e| trouble(&e))?;
    socket.set_nonblocking(true).map_err(|_| Trouble::Silent)?;
    Ok((socket, tls))
}

fn trouble(e: &io::Error) -> Trouble {
    let reason = e.get_ref().and_then(|e| e.downcast_ref());
    match (reason, e.kind()) {
        (Some(rustls::Error::InvalidCertificate(_)), _) => Trouble::Certificate,
        (_, ErrorKind::TimedOut | ErrorKind::WouldBlock) => Trouble::Silent,
        _ => Trouble::Refused,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;
    use tokio::time::timeout;

    #[test]
    fn o_tamanho_de_cada_mensagem_vem_do_cabecalho() {
        let size = |bytes: &[u8]| message_size(bytes).ok().flatten();
        assert_eq!(size(&[0x01, 0x01, 0, 12]), Some(32));
        // Um canal é completado até um múltiplo de quatro, mas o tamanho escrito é o dos dados.
        assert_eq!(size(&[0x40, 0, 0, 0]), Some(4));
        assert_eq!(size(&[0x40, 0, 0, 1]), Some(8));
        assert_eq!(size(&[0x7f, 0xff, 0xff, 0xff]), Some(4 + 65_536));
        for short in 0..4 {
            assert!(matches!(message_size(&[0x40, 0, 0, 1][..short]), Ok(None)));
        }
        // Nem STUN, nem canal: a conexão não é com um relay.
        for first in [0x80, 0xc0, b'H' | 0x80] {
            assert!(message_size(&[first, 0, 0, 0]).is_err());
        }
    }

    /// Em TCP nada garante que uma mensagem chegue de uma vez.
    #[tokio::test]
    async fn o_enchimento_que_chega_depois_nao_desloca_o_pacote_seguinte() -> io::Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let (near, far) = tokio::join!(
            TcpStream::connect(listener.local_addr()?),
            listener.accept()
        );
        let (mut stream, (mut far, _)) = (Stream::new(near?), far?);
        far.write_all(&[0x40, 0, 0, 5, 1, 2, 3, 4, 5]).await?;
        let early = timeout(Duration::from_millis(50), next(&mut stream)).await;
        assert!(early.is_err(), "faltam três bytes");
        far.write_all(&[0, 0, 0, 0x40, 1, 0, 1, 9, 0, 0, 0]).await?;
        assert_eq!(
            next(&mut stream).await?,
            [0x40, 0, 0, 5, 1, 2, 3, 4, 5, 0, 0, 0]
        );
        assert_eq!(next(&mut stream).await?, [0x40, 1, 0, 1, 9, 0, 0, 0]);
        Ok(())
    }

    async fn next(stream: &mut Stream) -> io::Result<Vec<u8>> {
        let place = poll_fn(|cx| stream.poll_receive(cx)).await?;
        Ok(stream.inbox[place].to_vec())
    }
}
