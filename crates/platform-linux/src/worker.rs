//! Threads com runtime próprio, que terminam quando alguém pede.

use std::future::Future;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use kkvm_platform::DeviceError;
use tokio::sync::watch;

/// Uma thread que atende o barramento e o compositor. Descartar encerra e espera.
pub(crate) struct Worker {
    quit: watch::Sender<bool>,
    thread: Option<JoinHandle<()>>,
}

/// O pedido de encerrar, do lado de quem trabalha.
pub(crate) struct Quit(watch::Receiver<bool>);

impl Worker {
    pub(crate) fn spawn<F: Future<Output = ()>>(
        name: &str,
        work: impl FnOnce(Quit) -> F + Send + 'static,
    ) -> Result<Self, DeviceError> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| DeviceError::Lost)?;
        let (quit, asked) = watch::channel(false);
        let thread = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || runtime.block_on(work(Quit(asked))))
            .map_err(|_| DeviceError::Lost)?;
        Ok(Self {
            quit,
            thread: Some(thread),
        })
    }

    /// Pede para encerrar, sem esperar.
    pub(crate) fn quit(&self) {
        self.quit.send_replace(true);
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.quit();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Quit {
    /// Termina quando alguém pede para encerrar.
    pub(crate) async fn asked(&mut self) {
        // Se quem pediria sumiu, também acabou.
        let _ = self.0.wait_for(|quit| *quit).await;
    }
}

/// Faz uma consulta curta. Em outra thread, porque quem chama pode já viver em um runtime.
pub(crate) fn ask<T: Send + 'static, F: Future<Output = Option<T>>>(
    limit: Duration,
    question: impl FnOnce() -> F + Send + 'static,
) -> Option<T> {
    let (answer, answered) = mpsc::channel();
    let _worker = Worker::spawn("kkvm-consulta", move |mut quit| async move {
        tokio::select! {
            biased;
            () = quit.asked() => {}
            found = question() => {
                let _ = answer.send(found);
            }
        }
    })
    .ok()?;
    answered.recv_timeout(limit).ok().flatten()
}
