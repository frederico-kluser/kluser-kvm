//! Fluxo de eventos do compositor, pelo protocolo EIS.

use std::cell::Cell;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::rc::Rc;
use std::time::Duration;

use kkvm_platform::DeviceError;
use reis::PendingRequestResult;
use reis::ei::{self, handshake::ContextType};
use reis::event::{Connection, Device, DeviceCapability, EiEvent, EiEventConverter};
use reis::handshake::EiHandshaker;
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;

/// Versão de `ei_device` a partir da qual quem aplica entrada confirma cada dispositivo.
const DEVICE_WITH_READY: u32 = 3;

/// Quanto esperar pelo compositor depois de a pessoa já ter consentido.
pub(super) const SETUP_LIMIT: Duration = Duration::from_secs(5);

pub(super) struct Stream {
    socket: AsyncFd<ei::Context>,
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
        let lost = |_| DeviceError::Lost;
        let context = ei::Context::new(UnixStream::from(socket)).map_err(lost)?;
        let socket = AsyncFd::with_interest(context, Interest::READABLE).map_err(lost)?;
        let mut hello = EiHandshaker::new("Kluser KVM", role);
        let greeting = async {
            loop {
                let event = receive(&socket).await?;
                let answer = hello.handle_event(event).map_err(|_| DeviceError::Lost)?;
                if let Some(answer) = answer {
                    return Ok(answer);
                }
            }
        };
        let answer = tokio::time::timeout(SETUP_LIMIT, greeting)
            .await
            .map_err(|_| DeviceError::Lost)??;
        Ok(Self {
            events: EiEventConverter::new(socket.get_ref(), answer),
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
                let event = receive(&self.socket).await?;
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

async fn receive(socket: &AsyncFd<ei::Context>) -> Result<ei::Event, DeviceError> {
    loop {
        match socket.get_ref().pending_event() {
            Some(PendingRequestResult::Request(event)) => return Ok(event),
            // Fala de um objeto que já acabou.
            Some(PendingRequestResult::InvalidObject(_)) => continue,
            Some(PendingRequestResult::ParseError(_)) => return Err(DeviceError::Lost),
            None => {}
        }
        let mut ready = socket.readable().await.map_err(|_| DeviceError::Lost)?;
        socket.get_ref().read().map_err(|_| DeviceError::Lost)?;
        ready.clear_ready();
    }
}
