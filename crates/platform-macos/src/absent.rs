//! Resposta fora do macOS: tudo indisponível, sem erro de compilação para quem usa o crate.

use kkvm_platform::{
    Availability, Cancel, Capability, Capture, DeviceError, Diagnosis, Function, Injector,
    LocalWatch, Missing, Platform, SessionKind,
};

pub(crate) struct Absent;

impl Platform for Absent {
    fn diagnosis(&self) -> Box<dyn Diagnosis> {
        Box::new(Absent)
    }
    fn capture(&self) -> Result<Box<dyn Capture>, DeviceError> {
        Err(DeviceError::Unsupported)
    }
    fn injector(&self, _: &Cancel) -> Result<Box<dyn Injector>, DeviceError> {
        Err(DeviceError::Unsupported)
    }
    fn local_watch(&self) -> Result<Box<dyn LocalWatch>, DeviceError> {
        Err(DeviceError::Unsupported)
    }
}

impl Diagnosis for Absent {
    fn session(&self) -> SessionKind {
        SessionKind::None
    }
    fn check(&self, function: Function) -> Capability {
        Capability {
            function,
            availability: Availability::Unavailable(Missing::NotBuilt),
            backend: None,
            limitations: Vec::new(),
            help: Some("Este adaptador só funciona no macOS."),
        }
    }
    fn request(&self, function: Function) -> Capability {
        self.check(function)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fora_do_macos_nada_e_oferecido() {
        let capability = Absent.diagnosis().request(Function::Control);
        assert!(!capability.availability.is_ready() && !capability.availability.can_request());
        assert_eq!(Absent.capture().err(), Some(DeviceError::Unsupported));
        assert_eq!(
            Absent.injector(&Cancel::default()).err(),
            Some(DeviceError::Unsupported)
        );
        assert_eq!(Absent.local_watch().err(), Some(DeviceError::Unsupported));
    }
}
