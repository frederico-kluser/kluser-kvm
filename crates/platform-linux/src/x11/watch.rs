//! Observação do teclado físico de quem recebe.

use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::thread::JoinHandle;

use kkvm_input_map::from_x11;
use kkvm_platform::{DeviceError, LocalSink, LocalWatch};

use super::devices::{Observer, Physical};
use super::{Bell, Fault, Link, wait};
use crate::session;
use crate::worker::Worker;

pub(crate) struct X11Watch {
    display: String,
    system_bus: Option<String>,
    running: Option<Running>,
}

struct Running {
    bell: Arc<Bell>,
    thread: JoinHandle<()>,
    _session: Option<Worker>,
}

impl X11Watch {
    pub(crate) fn open(display: &str, system_bus: Option<&str>) -> Result<Self, DeviceError> {
        if !Link::open(display)?.raw_input()? {
            return Err(DeviceError::Unsupported);
        }
        Ok(Self {
            display: display.to_owned(),
            system_bus: system_bus.map(str::to_owned),
            running: None,
        })
    }
}

impl LocalWatch for X11Watch {
    fn start(&mut self, sink: Arc<dyn LocalSink>) -> Result<(), DeviceError> {
        self.stop();
        let mut observer = Observer::open(&self.display, &Observer::KEYS)?;
        let (bell, wake) = Bell::new()?;
        let ringing = Arc::clone(&bell);
        let _session = session::guard(self.system_bus.as_deref(), move || ringing.leave())?;
        let ringing = Arc::clone(&bell);
        let thread = std::thread::Builder::new()
            .name("kkvm-x11-parada".into())
            .spawn(move || {
                if follow(&mut observer, &wake, &ringing, &*sink).is_err() {
                    // Sem observar, não há parada física: o controle não pode continuar.
                    sink.session_changed();
                }
            })
            .map_err(|_| DeviceError::Lost)?;
        self.running = Some(Running {
            bell,
            thread,
            _session,
        });
        Ok(())
    }

    fn stop(&mut self) {
        if let Some(running) = self.running.take() {
            running.bell.stop();
            let _ = running.thread.join();
        }
    }
}

impl Drop for X11Watch {
    fn drop(&mut self) {
        self.stop();
    }
}

fn follow(
    observer: &mut Observer,
    wake: &UnixStream,
    bell: &Bell,
    sink: &dyn LocalSink,
) -> Result<(), Fault> {
    while !bell.stopping() {
        bell.present()?;
        observer.drain(&mut |event| {
            if let Physical::Key {
                code,
                phase,
                repeat: false,
            } = event
                && let Some(key) = from_x11(code)
            {
                // Observar não consome: no X11 a tecla também chega ao aplicativo focado.
                sink.key(key, phase);
            }
        })?;
        wait([&observer.link], wake, None)?;
    }
    Ok(())
}
