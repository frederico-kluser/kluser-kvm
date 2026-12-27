use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};

use kkvm_guard::Gate;
use kkvm_platform::{Cancel, Capture, CaptureOptions, DeviceError, LocalSink, Platform};

use crate::line::{Inbox, Input};

type Job = Box<dyn FnOnce(&dyn Platform) + Send>;

/// Abre e fecha dispositivos em uma thread própria. O sistema pode mostrar um diálogo e demorar o quanto a
/// pessoa quiser, e nesse tempo a conversa com o par precisa continuar.
pub(crate) struct Devices {
    jobs: Sender<Job>,
    inbox: Inbox,
    cancel: Cancel,
}

impl Devices {
    pub fn start(platform: Box<dyn Platform>, inbox: Inbox) -> Self {
        let (jobs, queue) = channel::<Job>();
        std::thread::spawn(move || {
            for job in queue {
                job(&*platform);
            }
        });
        Self {
            jobs,
            inbox,
            cancel: Cancel::default(),
        }
    }

    fn run(&self, job: impl FnOnce(&dyn Platform) + Send + 'static) {
        // A thread só termina depois que este lado fecha a fila.
        let _ = self.jobs.send(Box::new(job));
    }

    /// Abre uma captura que entrega à guarda.
    pub fn capture(&self, options: CaptureOptions, gate: Arc<Gate>) {
        let inbox = self.inbox.clone();
        self.run(move |platform| {
            gate.expect_capture();
            let opened = platform.capture().and_then(|mut capture| {
                capture
                    .start(options, gate)
                    .map_err(|e| {
                        capture.stop();
                        e
                    })
                    .map(|()| capture)
            });
            inbox.put(Input::Capture(options.purpose, opened));
        });
    }

    /// Desinstala uma captura, o que pode esperar uma tecla subir.
    pub fn retire(&self, mut capture: Box<dyn Capture>) {
        self.run(move |_| capture.stop());
    }

    /// Prepara a aplicação de entrada e a observação do teclado de quem recebe.
    pub fn receive(&self, sink: Arc<dyn LocalSink>) {
        let (inbox, cancel) = (self.inbox.clone(), self.cancel.clone());
        self.run(move |platform| {
            let watch = platform.local_watch().and_then(|mut watch| {
                watch.start(sink)?;
                Ok(watch)
            });
            inbox.put(Input::Watch(watch));
            let injector = if cancel.is_cancelled() {
                Err(DeviceError::Declined)
            } else {
                platform.injector(&cancel)
            };
            inbox.put(Input::Injector(injector));
        });
    }
}

impl Drop for Devices {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}
