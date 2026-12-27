//! Filas entre as threads do processo. Nenhuma espera por outra: fila cheia é motivo para encerrar.

use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::Duration;

use kkvm_guard::Gate;
use kkvm_ipc::{Event, Frames, Order, frame};
use kkvm_platform::{Capture, DeviceError, Injector, KeyUsage, LocalWatch, Phase, Purpose};

const DEPTH: usize = 1_024;

/// O que chega à thread principal, além do que a guarda captura.
pub(crate) enum Input {
    Order(Order),
    Capture(Purpose, Result<Box<dyn Capture>, DeviceError>),
    Injector(Result<Box<dyn Injector>, DeviceError>),
    Watch(Result<Box<dyn LocalWatch>, DeviceError>),
    /// Tecla física em quem recebe.
    LocalKey(KeyUsage, Phase),
    /// Tecla de parada em quem recebe.
    LocalStop,
    SessionChanged,
    /// O painel parou de responder.
    Stalled,
    /// O painel fechou o pipe.
    Orphaned,
}

/// Entrada da thread principal. A guarda serve de campainha.
#[derive(Clone)]
pub(crate) struct Inbox {
    queue: SyncSender<Input>,
    gate: Arc<Gate>,
}

impl Inbox {
    pub fn new(gate: Arc<Gate>) -> (Self, Receiver<Input>) {
        let (queue, inputs) = sync_channel(DEPTH);
        (Self { queue, gate }, inputs)
    }

    /// Entrega, esperando lugar. Devolve falso se a sessão já acabou.
    pub fn put(&self, input: Input) -> bool {
        let sent = self.queue.send(input).is_ok();
        self.gate.wake();
        sent
    }

    /// Entrega sem esperar, para quem roda no contexto do sistema.
    pub fn try_put(&self, input: Input) -> bool {
        let sent = self.queue.try_send(input).is_ok();
        self.gate.wake();
        sent
    }
}

/// Saída para o painel. Quem envia nunca espera pelo pipe.
#[derive(Clone)]
pub(crate) struct Outbox {
    queue: SyncSender<Event>,
    full: Arc<AtomicBool>,
}

impl Outbox {
    pub fn new() -> (Self, Receiver<Event>) {
        let (queue, events) = sync_channel(DEPTH);
        let outbox = Self {
            queue,
            full: Arc::default(),
        };
        (outbox, events)
    }

    pub fn send(&self, event: Event) {
        if self.queue.try_send(event).is_err() {
            self.full.store(true, Ordering::Relaxed);
        }
    }

    /// Se algo se perdeu desde a última consulta, porque o painel não leu a tempo.
    pub fn overflowed(&self) -> bool {
        self.full.swap(false, Ordering::Relaxed)
    }
}

/// Espera o fim da escrita, com limite.
pub(crate) struct Written(Receiver<()>);

impl Written {
    pub fn wait(self, limit: Duration) {
        // O canal fecha quando a thread de escrita termina.
        let _ = self.0.recv_timeout(limit);
    }
}

/// Começa a escrever no pipe em uma thread própria, que termina quando não houver mais quem envie.
pub(crate) fn writer(mut output: impl Write + Send + 'static) -> (Outbox, Written) {
    let (outbox, events) = Outbox::new();
    let (alive, written) = sync_channel(0);
    std::thread::spawn(move || {
        let _alive: SyncSender<()> = alive;
        for event in events {
            let sent = output
                .write_all(&frame(&event))
                .and_then(|()| output.flush());
            // Pipe fechado: o painel morreu, e a leitura também vai perceber.
            if sent.is_err() {
                return;
            }
        }
    });
    (outbox, Written(written))
}

/// Pedidos do painel, na ordem.
pub(crate) struct Orders<R> {
    input: R,
    frames: Frames,
}

impl<R: Read> Orders<R> {
    pub fn new(input: R) -> Self {
        Self {
            input,
            frames: Frames::default(),
        }
    }
}

impl<R: Read> Iterator for Orders<R> {
    type Item = Order;

    /// `None` quando o pipe fecha ou traz algo que não é um pedido. Os dois casos deixam o processo sem
    /// comando.
    fn next(&mut self) -> Option<Order> {
        let mut chunk = [0; 4_096];
        loop {
            match self.frames.next() {
                Ok(Some(order)) => return Some(order),
                Ok(None) => {}
                Err(_) => return None,
            }
            match self.input.read(&mut chunk) {
                Ok(0) => return None,
                Ok(n) => self.frames.push(&chunk[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return None,
            }
        }
    }
}
