//! Observação do teclado físico de quem recebe.

use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use kkvm_input_map::from_x11;
use kkvm_platform::{DeviceError, LocalSink, LocalWatch};

use super::devices::{Observer, Physical};
use super::{Fault, Link, Waker, wait};

pub(crate) struct X11Watch {
    display: String,
    running: Option<(Arc<AtomicBool>, Waker, JoinHandle<()>)>,
}

impl X11Watch {
    pub(crate) fn open(display: &str) -> Result<Self, DeviceError> {
        if !Link::open(display)?.raw_input()? {
            return Err(DeviceError::Unsupported);
        }
        Ok(Self {
            display: display.to_owned(),
            running: None,
        })
    }
}

impl LocalWatch for X11Watch {
    fn start(&mut self, sink: Arc<dyn LocalSink>) -> Result<(), DeviceError> {
        self.stop();
        let mut observer = Observer::open(&self.display, &Observer::KEYS)?;
        let (waker, wake) = Waker::pair()?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("kkvm-x11-parada".into())
            .spawn(move || {
                if follow(&mut observer, &wake, &stopping, &*sink).is_err() {
                    // Sem observar, não há parada física: o controle não pode continuar.
                    sink.session_changed();
                }
            })
            .map_err(|_| DeviceError::Lost)?;
        self.running = Some((stop, waker, thread));
        Ok(())
    }

    fn stop(&mut self) {
        if let Some((stop, waker, thread)) = self.running.take() {
            stop.store(true, Ordering::Release);
            waker.wake();
            let _ = thread.join();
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
    stop: &AtomicBool,
    sink: &dyn LocalSink,
) -> Result<(), Fault> {
    while !stop.load(Ordering::Acquire) {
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
