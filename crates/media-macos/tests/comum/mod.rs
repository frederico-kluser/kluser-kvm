//! O que os ensaios deste crate dividem.
#![allow(dead_code)]

use std::cell::Cell;
use std::pin::pin;
use std::process::Command;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, JoinHandle, Thread};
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

/// Repete até dar certo. O sistema responde quando pode, não quando pedimos.
pub fn until(mut done: impl FnMut() -> bool) {
    let limit = Instant::now() + LONG;
    while !done() {
        assert!(Instant::now() < limit, "não aconteceu em {LONG:?}");
    }
}

/// Quem assiste.
pub struct Viewer {
    watching: Watching,
    /// Um aviso por imagem.
    shown: Receiver<()>,
    /// Quadros entregues.
    pushed: Cell<u32>,
}

impl Viewer {
    pub fn new(studio: &dyn Studio) -> Self {
        let (tell, shown) = channel();
        let (watching, reel) = Watching::new(move || {
            let _ = tell.send(());
        });
        studio.watch(Format::H264, reel);
        let pushed = Cell::new(0);
        Self {
            watching,
            shown,
            pushed,
        }
    }

    /// Entrega um quadro. `contiguous` diz se nenhum se perdeu antes dele.
    pub fn push(&self, frame: Coded, contiguous: bool) {
        self.pushed.set(self.pushed.get() + 1);
        self.watching.push(frame, self.pushed.get(), contiguous);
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

/// O que o computador gasta durante uma medida.
pub struct Meter {
    start: Instant,
    before: [f64; 3],
    graphics: JoinHandle<Vec<u32>>,
    stop: Sender<()>,
}

impl Meter {
    pub fn start() -> Self {
        let (stop, stopped) = channel();
        let graphics = thread::spawn(move || {
            let mut seen = Vec::new();
            while stopped.recv_timeout(Duration::from_secs(1)) == Err(RecvTimeoutError::Timeout) {
                seen.extend(graphics());
            }
            seen
        });
        Self {
            start: Instant::now(),
            before: processor(),
            graphics,
            stop,
        }
    }

    /// A média desde o começo, em porcentos de um núcleo e da placa inteira.
    pub fn summary(self) -> String {
        let (seconds, after) = (self.start.elapsed().as_secs_f64(), processor());
        drop(self.stop);
        let seen = self.graphics.join().expect("sem pânico");
        let [own, encodes, decodes] =
            std::array::from_fn(|who| (after[who] - self.before[who]) / seconds * 100.0);
        let graphics = match seen.len() as u32 {
            0 => "não informada".into(),
            count => format!("{}%", seen.iter().sum::<u32>() / count),
        };
        format!(
            "processador: {own:.0}% aqui, {encodes:.0}% no serviço de compressão e {decodes:.0}% no de \
             abertura; placa: {graphics}"
        )
    }
}

/// Segundos de processador que já gastaram este processo e os serviços do sistema que comprimem e abrem vídeo.
fn processor() -> [f64; 3] {
    let text = output("ps", &["-axo", "pid=,time=,comm="]);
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

/// Uso da placa neste instante, por todos os programas. O sistema não conta aqui o motor de vídeo.
fn graphics() -> Option<u32> {
    let text = output(
        "ioreg",
        &["-r", "-d", "1", "-w", "0", "-c", "IOAccelerator"],
    );
    let (_, rest) = text.split_once("\"Device Utilization %\"=")?;
    rest.split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

/// O que um programa do sistema escreve.
pub fn output(program: &str, arguments: &[&str]) -> String {
    let output = Command::new(program).args(arguments).output();
    String::from_utf8_lossy(&output.expect(program).stdout).into_owned()
}
