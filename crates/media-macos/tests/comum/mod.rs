//! O que os ensaios deste crate dividem.
#![allow(dead_code)]

use std::pin::pin;
use std::process::Command;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};
use std::time::{Duration, Instant};

use kkvm_lab::scene;
use kkvm_media::{Coded, Format, Picture, Studio, Watched, Watching};

/// Mais do que qualquer resposta do sistema demora.
pub const LONG: Duration = Duration::from_secs(20);

/// Espera, sem nenhum motor assíncrono. Entra em pânico depois de `patience`.
pub fn wait<T>(patience: Duration, future: impl Future<Output = T>) -> T {
    struct Unpark(Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Unpark(thread::current())));
    let limit = Instant::now() + patience;
    let mut future = pin!(future);
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut Context::from_waker(&waker)) {
            return value;
        }
        let left = limit.saturating_duration_since(Instant::now());
        assert!(!left.is_zero(), "sem resposta em {patience:?}");
        thread::park_timeout(left);
    }
}

/// O que já está pronto, sem esperar.
pub fn now<T>(future: impl Future<Output = T>) -> Option<T> {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => Some(value),
        Poll::Pending => None,
    }
}

/// Quem assiste.
pub struct Viewer {
    watching: Watching,
    /// Um aviso por imagem.
    shown: Receiver<()>,
}

impl Viewer {
    pub fn new(studio: &dyn Studio) -> Self {
        let (tell, shown) = channel();
        let (watching, reel) = Watching::new(move || {
            let _ = tell.send(());
        });
        studio.watch(Format::H264, reel);
        Self { watching, shown }
    }

    /// Entrega um quadro. `contiguous` diz se nenhum se perdeu antes dele.
    pub fn push(&self, frame: Coded, contiguous: bool) {
        self.watching.push(frame, contiguous);
    }

    /// Espera a próxima imagem. O número diz quantas já houve.
    pub fn see(&self) -> (u64, Picture) {
        self.shown.recv_timeout(LONG).expect("imagem");
        self.watching.screen().latest().expect("imagem")
    }

    pub fn news(&self) -> Watched {
        wait(LONG, self.watching.next())
    }
}

/// O número da cena que ocupa uma imagem.
pub fn number(picture: &Picture) -> Result<u32, String> {
    scene::read((picture.width, picture.height), |x, y| picture.rgb(x, y))
}

/// Segundos de processador que já gastaram este processo e os serviços do sistema que comprimem e abrem vídeo.
pub fn processor() -> [f64; 3] {
    let output = Command::new("ps")
        .args(["-axo", "pid=,time=,comm="])
        .output();
    let text = String::from_utf8_lossy(&output.expect("ps").stdout).into_owned();
    let mine = std::process::id().to_string();
    let mut spent = [0.0; 3];
    for line in text.lines() {
        let mut words = line.split_whitespace();
        let (Some(pid), Some(time)) = (words.next(), words.next()) else {
            continue;
        };
        let who = match line {
            _ if pid == mine => 0,
            _ if line.contains("VTEncoderXPCService") => 1,
            _ if line.contains("VTDecoderXPCService") => 2,
            _ => continue,
        };
        let add = |total: f64, part: &str| total * 60.0 + part.parse().unwrap_or(0.0);
        spent[who] += time.split(':').fold(0.0, add);
    }
    spent
}
