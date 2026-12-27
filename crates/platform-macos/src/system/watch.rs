//! Observação do teclado de quem recebe.

use super::awake::Awake;
use super::event::KEYS;
use super::tap::{Ear, Line, Tap};
use super::{ffi, session};
use crate::capture::Input;
use crate::diagnosis::Memory;
use crate::watch::Observer;
use kkvm_platform::{DeviceError, LocalSink, Verdict};
use std::sync::Arc;
use std::time::Duration;

pub(crate) struct LocalWatch {
    memory: Arc<Memory>,
    running: Option<(Tap<Observer>, Awake)>,
}

impl Ear for Observer {
    // Aplicar uma senha faz parte do uso. A tecla de parada não chega enquanto o campo está em foco.
    const SECURE_INPUT_ENDS: bool = false;

    fn hear(&mut self, input: Input, _: Duration) -> Verdict {
        match input {
            Input::Key(event) => self.key(event),
            _ => Verdict::Pass,
        }
    }

    fn lost(&mut self, _: DeviceError) {
        // Sem ver o teclado daqui, a pessoa não teria como parar por ele.
        self.session_changed();
    }
}

impl LocalWatch {
    pub(crate) fn new(memory: Arc<Memory>) -> Self {
        Self {
            memory,
            running: None,
        }
    }
}

impl kkvm_platform::LocalWatch for LocalWatch {
    fn start(&mut self, sink: Arc<dyn LocalSink>) -> Result<(), DeviceError> {
        self.stop();
        if !session::usable() {
            return Err(DeviceError::SessionChanged);
        }
        if !ffi::accessibility() {
            return Err(DeviceError::Permission);
        }
        let line = Line::new(Arc::clone(&self.memory));
        let tap = Tap::open(line, Observer::new(sink), KEYS, || {})?;
        self.running = Some((tap, Awake::new()));
        Ok(())
    }

    fn stop(&mut self) {
        self.running = None;
    }
}
