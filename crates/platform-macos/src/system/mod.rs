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

pub use awake::Awake as InputActivity;
pub use ffi::be_interactive;

/// Solicita baixa latência para este processo sem abrir dispositivos,
/// pedir permissões ou impedir que o computador durma.
pub fn input_activity() -> InputActivity {
    InputActivity::new()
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
