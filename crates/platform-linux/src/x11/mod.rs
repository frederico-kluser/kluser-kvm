//! Servidor X11 de verdade, falado em Rust puro.
//!
//! O X11 confia em todos os programas da sessão: qualquer um pode observar ou fabricar entrada. O
//! adaptador diz isso à pessoa em vez de fingir exclusividade.

mod capture;
mod devices;
mod inject;
mod watch;

pub(crate) use capture::X11Capture;
pub(crate) use inject::X11Injector;
pub(crate) use watch::X11Watch;

use std::io::{Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use kkvm_platform::{
    Availability, Backend, Capability, DeviceError, Function, InjectError, Limitation, Missing,
};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use x11rb::connection::{Connection as _, RequestConnection as _};
use x11rb::errors::{ConnectionError, ReplyError, ReplyOrIdError};
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xinput::ConnectionExt as _;
use x11rb::protocol::xproto::{ConnectionExt as _, Window};
use x11rb::protocol::{Event, xinput, xtest};
use x11rb::rust_connection::RustConnection;

use crate::detect::XServer;

/// Falha ao falar com o servidor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fault {
    /// A conexão caiu.
    Gone,
    /// O servidor não faz o que foi pedido.
    Refused,
    /// Outro programa detém o recurso.
    Busy,
    /// A sessão gráfica foi bloqueada, trocada ou vai suspender.
    Away,
}

impl From<ConnectionError> for Fault {
    fn from(error: ConnectionError) -> Self {
        match error {
            ConnectionError::UnsupportedExtension => Self::Refused,
            _ => Self::Gone,
        }
    }
}

impl From<ReplyError> for Fault {
    fn from(error: ReplyError) -> Self {
        match error {
            ReplyError::ConnectionError(error) => error.into(),
            ReplyError::X11Error(_) => Self::Refused,
        }
    }
}

impl From<ReplyOrIdError> for Fault {
    fn from(error: ReplyOrIdError) -> Self {
        match error {
            ReplyOrIdError::ConnectionError(error) => error.into(),
            _ => Self::Refused,
        }
    }
}

impl From<Fault> for DeviceError {
    fn from(fault: Fault) -> Self {
        match fault {
            Fault::Gone => Self::Lost,
            Fault::Refused => Self::Unsupported,
            Fault::Busy => Self::Busy,
            Fault::Away => Self::SessionChanged,
        }
    }
}

impl From<Fault> for InjectError {
    fn from(fault: Fault) -> Self {
        match fault {
            Fault::Gone | Fault::Away => Self::Lost,
            Fault::Refused | Fault::Busy => Self::Rejected,
        }
    }
}

/// Uma conexão com o servidor.
pub(crate) struct Link {
    pub(crate) conn: RustConnection,
    pub(crate) root: Window,
}

impl Link {
    pub(crate) fn open(display: &str) -> Result<Self, Fault> {
        let (conn, screen) = RustConnection::connect(Some(display)).map_err(|_| Fault::Gone)?;
        let root = conn.setup().roots[screen].root;
        Ok(Self { conn, root })
    }

    /// Próximo evento já recebido, sem esperar.
    pub(crate) fn next(&self) -> Result<Option<Event>, Fault> {
        Ok(self.conn.poll_for_event()?)
    }

    /// Espera o servidor processar tudo o que já foi pedido por esta conexão.
    pub(crate) fn sync(&self) -> Result<(), Fault> {
        self.conn.get_input_focus()?.reply()?;
        Ok(())
    }

    /// Anuncia o XInput 2.2 e confere se o servidor fala ao menos o 2.1: só a partir dele os
    /// eventos crus continuam chegando enquanto outro cliente prende o teclado ou o mouse.
    pub(crate) fn raw_input(&self) -> Result<bool, Fault> {
        if self
            .conn
            .extension_information(xinput::X11_EXTENSION_NAME)?
            .is_none()
        {
            return Ok(false);
        }
        let version = self.conn.xinput_xi_query_version(2, 2)?.reply()?;
        Ok((version.major_version, version.minor_version) >= (2, 1))
    }

    pub(crate) fn fake_input(&self) -> Result<bool, Fault> {
        Ok(self
            .conn
            .extension_information(xtest::X11_EXTENSION_NAME)?
            .is_some())
    }

    fn kind(&self) -> Result<XServer, Fault> {
        if self.conn.query_extension(b"XWAYLAND")?.reply()?.present {
            return Ok(XServer::Xwayland);
        }
        // O XWayland antigo não declara a extensão, mas batiza os monitores com o próprio nome.
        let Ok(resources) = self.resources() else {
            return Ok(XServer::Native);
        };
        for output in resources.outputs {
            let info = self
                .conn
                .randr_get_output_info(output, resources.config_timestamp)?
                .reply()?;
            if info.name.starts_with(b"XWAYLAND") {
                return Ok(XServer::Xwayland);
            }
        }
        Ok(XServer::Native)
    }

    fn resources(&self) -> Result<x11rb::protocol::randr::GetScreenResourcesCurrentReply, Fault> {
        Ok(self
            .conn
            .randr_get_screen_resources_current(self.root)?
            .reply()?)
    }
}

impl AsFd for Link {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.conn.stream().as_fd()
    }
}

/// Que servidor atende no endereço, se algum.
pub(crate) fn probe(display: &str) -> Option<XServer> {
    Link::open(display).ok()?.kind().ok()
}

/// Situação de uma função neste servidor.
pub(crate) fn check(display: &str, function: Function) -> Capability {
    let has = |test: fn(&Link) -> Result<bool, Fault>| {
        Link::open(display).and_then(|link| test(&link)) == Ok(true)
    };
    let (ready, limitations, help) = match function {
        Function::Control => (
            has(Link::raw_input),
            capture::LIMITATIONS,
            "Este servidor X11 não tem o XInput 2.1, necessário para controlar outro computador.",
        ),
        Function::Receive => (
            has(Link::fake_input),
            inject::LIMITATIONS,
            "Este servidor X11 está sem a extensão XTEST, necessária para receber comandos.",
        ),
        Function::ShareScreen | Function::Discover => return crate::linux::not_built(function),
    };
    Capability {
        function,
        availability: if ready {
            Availability::Granted
        } else {
            Availability::Unavailable(Missing::X11Extension)
        },
        backend: ready.then_some(Backend::X11),
        limitations: if ready {
            limitations.to_vec()
        } else {
            Vec::new()
        },
        help: (!ready).then_some(help),
    }
}

/// Recados de outras threads para a que dorme em [`wait`].
pub(crate) struct Bell {
    stop: AtomicBool,
    away: AtomicBool,
    wake: UnixStream,
}

impl Bell {
    /// A campainha e o lado de quem dorme.
    pub(crate) fn new() -> Result<(Arc<Self>, UnixStream), DeviceError> {
        let (near, far) = UnixStream::pair().map_err(|_| DeviceError::Lost)?;
        // Nem quem acorda nem quem dorme pode ficar preso neste par.
        near.set_nonblocking(true)
            .and_then(|()| far.set_nonblocking(true))
            .map_err(|_| DeviceError::Lost)?;
        let bell = Self {
            stop: AtomicBool::new(false),
            away: AtomicBool::new(false),
            wake: near,
        };
        Ok((Arc::new(bell), far))
    }

    /// Pede para encerrar.
    pub(crate) fn stop(&self) {
        self.ring(&self.stop);
    }

    /// Avisa que a sessão gráfica foi bloqueada, trocada ou vai suspender.
    pub(crate) fn leave(&self) {
        self.ring(&self.away);
    }

    pub(crate) fn stopping(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    /// Falha quando a sessão não é mais da pessoa.
    pub(crate) fn present(&self) -> Result<(), Fault> {
        if self.away.load(Ordering::Acquire) {
            return Err(Fault::Away);
        }
        Ok(())
    }

    fn ring(&self, message: &AtomicBool) {
        message.store(true, Ordering::Release);
        // Cheio significa que já há um aviso esperando.
        let _ = (&self.wake).write(&[1]);
    }
}

/// Dorme até algo chegar ou o prazo vencer. Os eventos que a biblioteca já leu não acordam o
/// descritor: quem chama esvazia as filas antes.
pub(crate) fn wait<const N: usize>(
    links: [&Link; N],
    mut wake: &UnixStream,
    limit: Option<Duration>,
) -> Result<(), Fault> {
    let limit = limit.map(|limit| Timespec {
        tv_sec: limit.as_secs() as i64,
        tv_nsec: limit.subsec_nanos().into(),
    });
    let mut fds: Vec<PollFd<'_>> = links
        .iter()
        .map(|link| link.as_fd())
        .chain([wake.as_fd()])
        .map(|fd| PollFd::from_borrowed_fd(fd, PollFlags::IN))
        .collect();
    match poll(&mut fds, limit.as_ref()) {
        Ok(_) | Err(Errno::INTR) => {}
        Err(_) => return Err(Fault::Gone),
    }
    while matches!(wake.read(&mut [0; 64]), Ok(read) if read > 0) {}
    Ok(())
}

/// Confiança mais ampla do X11, comum a tudo o que passa por aqui.
const SHARED: Limitation = Limitation::SharedX11Trust;
