//! Porta de entrada do sistema.

use kkvm_platform::{
    Availability, Cancel, Capability, Capture, DeviceError, Diagnosis, Function, Injector,
    LocalWatch, Missing, Platform, SessionKind,
};

use crate::detect::Environment;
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

impl Linux {
    fn display(&self) -> Result<&str, DeviceError> {
        match (self.environment.session(), &self.environment.display) {
            (SessionKind::X11, Some(display)) => Ok(display),
            _ => Err(DeviceError::Unsupported),
        }
    }
}

impl Platform for Linux {
    fn diagnosis(&self) -> Box<dyn Diagnosis> {
        Box::new(Doctor {
            environment: self.environment.clone(),
        })
    }

    fn capture(&self) -> Result<Box<dyn Capture>, DeviceError> {
        Ok(Box::new(X11Capture::open(self.display()?)?))
    }

    fn injector(&self, _: &Cancel) -> Result<Box<dyn Injector>, DeviceError> {
        Ok(Box::new(X11Injector::open(self.display()?)?))
    }

    fn local_watch(&self) -> Result<Box<dyn LocalWatch>, DeviceError> {
        Ok(Box::new(X11Watch::open(self.display()?)?))
    }
}

struct Doctor {
    environment: Environment,
}

impl Diagnosis for Doctor {
    fn session(&self) -> SessionKind {
        self.environment.session()
    }

    fn check(&self, function: Function) -> Capability {
        match (self.session(), &self.environment.display) {
            (SessionKind::X11, Some(display)) => x11::check(display, function),
            _ => unavailable(
                function,
                Missing::GraphicalSession,
                "Abra o programa dentro de uma sessão gráfica.",
            ),
        }
    }

    fn request(&self, function: Function) -> Capability {
        // O X11 não tem o que pedir.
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

/// Funções que outros adaptadores atendem.
pub(crate) fn not_built(function: Function) -> Capability {
    unavailable(
        function,
        Missing::NotBuilt,
        "Esta parte do programa não cuida desta função.",
    )
}
