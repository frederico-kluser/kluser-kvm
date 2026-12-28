//! Porta de entrada do sistema.

use std::cell::Cell;

use kkvm_platform::{
    Availability, Backend, Cancel, Capability, Capture, DeviceError, Diagnosis, Function, Injector,
    LocalWatch, Missing, Platform, SessionKind,
};

use crate::detect::Environment;
use crate::wayland::{self, PortalCapture, PortalInjector, PortalWatch};
use crate::x11::{self, X11Capture, X11Injector, X11Watch};

/// Roda `body` com a plataforma da sessão deste processo. Sem sessão gráfica, ela só diagnostica.
pub fn run(body: impl FnOnce(Box<dyn Platform>) -> i32 + Send + 'static) -> i32 {
    body(open(Environment::current()))
}

/// Plataforma de uma sessão qualquer. A sessão é conferida a cada chamada, e nada é aberto antes
/// de ser pedido.
pub fn open(environment: Environment) -> Box<dyn Platform> {
    Box::new(Linux { environment })
}

struct Linux {
    environment: Environment,
}

impl Platform for Linux {
    fn diagnosis(&self) -> Box<dyn Diagnosis> {
        Box::new(Doctor {
            environment: self.environment.clone(),
            mute: Cell::default(),
        })
    }

    fn capture(&self) -> Result<Box<dyn Capture>, DeviceError> {
        let environment = &self.environment;
        Ok(match Route::of(environment) {
            Route::X11(display) => Box::new(X11Capture::open(
                display,
                environment.system_bus.as_deref(),
            )?),
            Route::Wayland => Box::new(PortalCapture::open(environment)?),
            Route::None => return Err(DeviceError::Unsupported),
        })
    }

    fn injector(&self, cancel: &Cancel) -> Result<Box<dyn Injector>, DeviceError> {
        let environment = &self.environment;
        Ok(match Route::of(environment) {
            Route::X11(display) => Box::new(X11Injector::open(display)?),
            Route::Wayland => Box::new(PortalInjector::open(environment, cancel)?),
            Route::None => return Err(DeviceError::Unsupported),
        })
    }

    fn local_watch(&self) -> Result<Box<dyn LocalWatch>, DeviceError> {
        let environment = &self.environment;
        Ok(match Route::of(environment) {
            Route::X11(display) => {
                Box::new(X11Watch::open(display, environment.system_bus.as_deref())?)
            }
            Route::Wayland => Box::new(PortalWatch::open(environment)?),
            Route::None => return Err(DeviceError::Unsupported),
        })
    }
}

/// Quem atende a sessão.
enum Route<'a> {
    X11(&'a str),
    Wayland,
    None,
}

impl<'a> Route<'a> {
    fn of(environment: &'a Environment) -> Self {
        match (environment.session(), &environment.display) {
            (SessionKind::X11, Some(display)) => Self::X11(display),
            (SessionKind::Wayland, _) => Self::Wayland,
            _ => Self::None,
        }
    }
}

struct Doctor {
    environment: Environment,
    /// O portal já deixou esta consulta sem resposta. As outras funções não esperam tudo de novo.
    mute: Cell<bool>,
}

impl Diagnosis for Doctor {
    fn session(&self) -> SessionKind {
        self.environment.session()
    }

    fn check(&self, function: Function) -> Capability {
        if function == Function::Discover {
            return network();
        }
        match Route::of(&self.environment) {
            Route::None => unavailable(
                function,
                Missing::GraphicalSession,
                "Abra o programa dentro de uma sessão gráfica.",
            ),
            // Nos dois tipos de sessão o seletor é sempre o portal ScreenCast.
            _ if function == Function::ShareScreen => {
                wayland::check(&self.environment, function, &self.mute)
            }
            Route::X11(display) => x11::check(display, function),
            Route::Wayland => wayland::check(&self.environment, function, &self.mute),
        }
    }

    fn request(&self, function: Function) -> Capability {
        // O X11 não tem o que pedir, e os portais só perguntam quando o uso começa.
        self.check(function)
    }
}

pub(crate) fn unavailable(function: Function, missing: Missing, help: &'static str) -> Capability {
    Capability {
        function,
        availability: Availability::Unavailable(missing),
        backend: None,
        limitations: Vec::new(),
        help: Some(help),
    }
}

/// A descoberta não depende da sessão gráfica nem de permissão. Um firewall pode barrá-la, e daqui
/// não dá para saber.
fn network() -> Capability {
    Capability {
        function: Function::Discover,
        availability: Availability::Unverified,
        backend: Some(Backend::Mdns),
        limitations: Vec::new(),
        help: Some(
            "Se este computador tiver um firewall ligado, libere nele o mDNS e a porta 19446 (TCP).",
        ),
    }
}
