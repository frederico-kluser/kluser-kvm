//! Fluxo de eventos do compositor, pelo protocolo EIS.

use std::cell::Cell;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::rc::Rc;
use std::time::Duration;

use kkvm_platform::DeviceError;
use reis::PendingRequestResult;
use reis::ei::{self, handshake::ContextType};
use reis::event::{Connection, Device, DeviceCapability, EiEvent, EiEventConverter};
use reis::handshake::{EiHandshaker, HandshakeResp};
use tokio::io::Interest;

/// Versão de `ei_device` a partir da qual quem aplica entrada confirma cada dispositivo.
const DEVICE_WITH_READY: u32 = 3;

/// Quanto esperar pelo compositor depois de a pessoa já ter consentido.
pub(super) const SETUP_LIMIT: Duration = Duration::from_secs(5);

pub(super) struct Stream {
    socket: Socket,
    events: EiEventConverter,
    role: ContextType,
    wanted: &'static [DeviceCapability],
    settled: Rc<Cell<bool>>,
}

impl Stream {
    /// Apresenta-se ao compositor. Os dispositivos de `wanted` chegam depois, por [`Self::next`].
    pub(super) async fn open(
        socket: OwnedFd,
        role: ContextType,
        wanted: &'static [DeviceCapability],
    ) -> Result<Self, DeviceError> {
        // Com esta variável, a biblioteca escreve cada tecla na saída de erro.
        if std::env::var_os("REIS_DEBUG").is_some_and(|value| !value.is_empty()) {
            return Err(DeviceError::Unsupported);
        }
        let socket = Socket::open(socket.into()).map_err(|_| DeviceError::Lost)?;
        let answer = tokio::time::timeout(SETUP_LIMIT, socket.greet(role))
            .await
            .map_err(|_| DeviceError::Lost)??;
        Ok(Self {
            events: EiEventConverter::new(&socket.context, answer),
            socket,
            role,
            wanted,
            settled: Rc::default(),
        })
    }

    pub(super) fn connection(&self) -> &Connection {
        self.events.connection()
    }

    /// Se o compositor já anunciou tudo o que tinha para o que foi pedido.
    pub(super) fn settled(&self) -> bool {
        self.settled.get()
    }

    /// Próximo evento. Falha quando o compositor encerra. Desistir da espera não perde nada.
    pub(super) async fn next(&mut self) -> Result<EiEvent, DeviceError> {
        loop {
            let Some(event) = self.events.next_event() else {
                let event = self.socket.receive().await?;
                self.events
                    .handle_event(event)
                    .map_err(|_| DeviceError::Lost)?;
                continue;
            };
            match &event {
                EiEvent::SeatAdded(added) => {
                    let wanted = self.wanted.iter().copied().collect();
                    added.seat.bind_capabilities(wanted);
                    let done = self.connection().connection().sync(1);
                    let settled = Rc::clone(&self.settled);
                    self.events
                        .add_callback_handler(done, move |_| settled.set(true));
                    self.flush()?;
                }
                EiEvent::DeviceAdded(added) if self.role == ContextType::Sender => {
                    let device = added.device.device();
                    if device.version() >= DEVICE_WITH_READY {
                        device.ready();
                        self.flush()?;
                    }
                }
                EiEvent::Disconnected(_) => return Err(DeviceError::Lost),
                _ => {}
            }
            return Ok(event);
        }
    }

    fn flush(&self) -> Result<(), DeviceError> {
        self.connection().flush().map_err(|_| DeviceError::Lost)
    }
}

/// Se o dispositivo faz tudo o que `needs` pede.
pub(super) fn does(device: &Device, needs: &[DeviceCapability]) -> bool {
    needs.iter().all(|need| device.has_capability(*need))
}

/// O soquete, visto por quem interpreta e por quem espera.
struct Socket {
    context: ei::Context,
    ready: tokio::net::UnixStream,
}

impl Socket {
    fn open(socket: UnixStream) -> io::Result<Self> {
        socket.set_nonblocking(true)?;
        Ok(Self {
            ready: tokio::net::UnixStream::from_std(socket.try_clone()?)?,
            context: ei::Context::new(socket)?,
        })
    }

    async fn greet(&self, role: ContextType) -> Result<HandshakeResp, DeviceError> {
        let mut hello = EiHandshaker::new("Kluser KVM", role);
        loop {
            let event = self.receive().await?;
            let answer = hello.handle_event(event).map_err(|_| DeviceError::Lost)?;
            if let Some(answer) = answer {
                return Ok(answer);
            }
        }
    }

    async fn receive(&self) -> Result<ei::Event, DeviceError> {
        loop {
            match self.context.pending_event() {
                Some(PendingRequestResult::Request(event)) => return Ok(event),
                // Fala de um objeto que já acabou.
                Some(PendingRequestResult::InvalidObject(_)) => continue,
                Some(PendingRequestResult::ParseError(_)) => return Err(DeviceError::Lost),
                None => {}
            }
            self.read().await.map_err(|_| DeviceError::Lost)?;
        }
    }

    /// Espera chegar algo e lê tudo.
    async fn read(&self) -> io::Result<()> {
        self.ready.readable().await?;
        let mut read = Ok(0);
        let _ = self.ready.try_io(Interest::READABLE, || {
            read = self.context.read();
            // A leitura só para quando não há mais nada, e é isso que o tokio precisa saber.
            Err::<(), _>(io::ErrorKind::WouldBlock.into())
        });
        read.map(drop)
    }
}
