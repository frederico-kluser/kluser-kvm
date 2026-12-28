//! Tudo o que chama o macOS.

mod awake;
mod caps;
mod capture;
mod desk;
mod event;
mod ffi;
mod hotkey;
pub(crate) mod main_loop;
mod probe;
mod session;
mod state;
mod tap;
mod watch;

#[cfg(feature = "bench")]
pub mod bench {
    //! Temporização da bancada sem abrir dispositivos nem pedir permissões.

    /// Solicita a mesma precisão da captura e da aplicação reais. Devolver
    /// o objeto ao fim da sessão permite ao sistema voltar a poupar energia.
    pub fn input_activity() -> impl Drop {
        super::awake::Awake::new()
    }
}

use crate::diagnosis::{Diagnoser, Memory};
use crate::inject::Applier;
use kkvm_platform::{Cancel, Capture, DeviceError, Diagnosis, Injector, LocalWatch, Platform};
use std::sync::Arc;

/// A plataforma deste computador.
#[derive(Default)]
pub(crate) struct Mac {
    memory: Arc<Memory>,
}

fn ready() -> Result<(), DeviceError> {
    if !session::exists() {
        Err(DeviceError::Unsupported)
    } else if !ffi::accessibility() {
        // O pedido fica no diagnóstico, por decisão da pessoa. Aqui nada abre diálogo.
        Err(DeviceError::Permission)
    } else {
        Ok(())
    }
}

impl Platform for Mac {
    fn diagnosis(&self) -> Box<dyn Diagnosis> {
        Box::new(Diagnoser::new(probe::System, Arc::clone(&self.memory)))
    }

    fn capture(&self) -> Result<Box<dyn Capture>, DeviceError> {
        ready()?;
        Ok(Box::new(capture::Capture::new(Arc::clone(&self.memory))))
    }

    fn injector(&self, _: &Cancel) -> Result<Box<dyn Injector>, DeviceError> {
        ready()?;
        if !session::usable() {
            return Err(DeviceError::SessionChanged);
        }
        Ok(Box::new(Applier::new(
            desk::Mac::new(),
            desk::double_click(),
        )))
    }

    fn local_watch(&self) -> Result<Box<dyn LocalWatch>, DeviceError> {
        ready()?;
        Ok(Box::new(watch::LocalWatch::new(Arc::clone(&self.memory))))
    }
}
