//! Perguntas de permissão ao macOS.

use super::ffi;
use crate::diagnosis::{Access, Probe, Version};
use objc2_core_graphics::{
    CGPreflightScreenCaptureAccess, CGRequestPostEventAccess, CGRequestScreenCaptureAccess,
    CGSessionCopyCurrentDictionary,
};
use objc2_foundation::NSProcessInfo;
use objc2_io_kit::{IOHIDAccessType, IOHIDCheckAccess, IOHIDRequestType};

pub(crate) struct System;

impl Probe for System {
    fn graphical_session(&self) -> bool {
        CGSessionCopyCurrentDictionary().is_some()
    }

    fn version(&self) -> Version {
        let version = NSProcessInfo::processInfo().operatingSystemVersion();
        let part = |n: isize| u32::try_from(n).unwrap_or(0);
        Version(part(version.majorVersion), part(version.minorVersion))
    }

    fn input(&self) -> Access {
        if ffi::accessibility() {
            return Access::Granted;
        }
        // Acessibilidade só responde sim ou não. A permissão de aplicar eventos, que vem junto com
        // ela, também diz se alguém já respondeu.
        match IOHIDCheckAccess(IOHIDRequestType::PostEvent) {
            IOHIDAccessType::Unknown => Access::NeverAsked,
            _ => Access::Denied,
        }
    }

    fn screen(&self) -> bool {
        CGPreflightScreenCaptureAccess()
    }

    fn ask_input(&self) {
        ffi::ask_accessibility();
        // Com a permissão nova o pedido acima pode não listar o programa nos Ajustes.
        if self.version().hides_full_access() {
            CGRequestPostEventAccess();
        }
    }

    fn ask_screen(&self) {
        CGRequestScreenCaptureAccess();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Só consulta, então é seguro em qualquer máquina. O valor depende dela.
    #[test]
    fn consultas_respondem_e_sao_estaveis() {
        assert!(System.version() >= Version(11, 0), "{:?}", System.version());
        assert_eq!(System.input(), System.input());
        assert_eq!(System.screen(), System.screen());
    }
}
