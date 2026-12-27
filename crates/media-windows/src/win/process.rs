//! Um processo por escolha. Abrir o seletor no Windows Server 2025 deixa
//! recursos do Windows vivos até o fim do processo, mesmo depois de cancelar.
//! Só o auxiliar possui o seletor, a fonte escolhida e os recursos da captura.

use std::io::{self, BufWriter, IsTerminal, Read};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{self, Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, Builder};
use std::time::{Duration, Instant};

use kkvm_media::{Area, Closer, Coded, End, Outlet, Turn};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, GetForegroundWindow, GetWindowThreadProcessId,
};

use super::share::{self, Feed, Line};
use super::{capture, know_dpi, library};
use crate::pipe::{self, Reply, Request};

const POLL: Duration = Duration::from_millis(30);
const TIMEOUT: Duration = Duration::from_secs(2);
const ARG: &str = "mostrar";

pub(super) fn program() -> Option<PathBuf> {
    let mut folder = std::env::current_exe().ok()?;
    folder.pop();
    #[cfg(test)]
    if folder.ends_with("deps") {
        folder.pop();
    }
    let file = folder.join("kluser-kvm-captura.exe");
    file.is_file().then_some(file)
}

/// O processo filho só pode trazer a própria janela à frente quando a janela
/// na frente é deste programa. Quem está usando outro programa não é interrompido.
fn foreground() -> bool {
    let mut id = 0;
    // SAFETY: pede só o número do processo à frente e escreve em uma variável local.
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut id));
    }
    id == process::id()
}

pub(super) fn start(outlet: Outlet) -> Closer {
    let (cancel, stop) = channel();
    let (finished, done) = channel();
    let ending = outlet.clone();
    let stopped = cancel.clone();
    let launch = Builder::new().name("seletor".into()).spawn(move || {
        let why = supervise(&ending, &stop, stopped).unwrap_or(End::Failed);
        ending.end(why);
        let _ = finished.send(());
    });
    if launch.is_err() {
        outlet.end(End::Failed);
    }
    Closer::new(move || {
        // Desperta também quem estiver esperando em turn().
        outlet.end(End::Cancelled);
        let _ = cancel.send(());
        let _ = done.recv_timeout(TIMEOUT + Duration::from_millis(500));
    })
}

struct Guard(Child);

impl Drop for Guard {
    fn drop(&mut self) {
        // Um erro de leitura, falha ao criar a thread ou pânico também encerra o auxiliar.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn supervise(
    outlet: &Outlet,
    stop: &Receiver<()>,
    stopped: std::sync::mpsc::Sender<()>,
) -> io::Result<End> {
    while !foreground() {
        if !matches!(stop.recv_timeout(POLL), Err(RecvTimeoutError::Timeout)) {
            return Ok(End::Cancelled);
        }
    }
    let Some(program) = program() else {
        return Ok(End::Unsupported);
    };
    let mut child = Guard(
        Command::new(program)
            .arg(ARG)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()?,
    );
    if stop.try_recv().is_ok() {
        return Ok(End::Cancelled);
    }
    let mut input = child.0.stdin.take().expect("pipe de entrada");
    let reader = child.0.stdout.take().expect("pipe de saída");
    let waiting = Arc::new(AtomicBool::new(true));
    // SAFETY: é o identificador do processo que acabamos de criar.
    let _ = unsafe { AllowSetForegroundWindow(child.0.id()) };
    pipe::hello(&mut input, process::id())?;
    let orders = Arc::new(Mutex::new(Some(input)));
    let exchange = {
        let outlet = outlet.clone();
        let orders = orders.clone();
        let waiting = waiting.clone();
        Builder::new().name("quadros".into()).spawn(move || {
            let result = transfer(reader, &orders, &outlet, &waiting);
            outlet.end(result.unwrap_or(End::Failed));
            let _ = stopped.send(());
        })?
    };
    loop {
        if !matches!(stop.recv_timeout(POLL), Err(RecvTimeoutError::Timeout)) {
            break;
        }
        if child.0.try_wait()?.is_some() {
            // Dar ao leitor a vez de retirar o motivo do fim, se houver.
            let _ = stop.recv_timeout(POLL);
            break;
        }
        if waiting.load(Ordering::Acquire) && foreground() {
            // SAFETY: a pessoa voltou à janela deste processo, o filho está vivo.
            let _ = unsafe { AllowSetForegroundWindow(child.0.id()) };
        }
    }
    outlet.end(End::Failed);
    // Fechar o pipe manda parar até se a captura estiver esperando a primeira vez.
    orders.lock().unwrap_or_else(PoisonError::into_inner).take();
    let deadline = Instant::now() + TIMEOUT;
    while child.0.try_wait()?.is_none() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    drop(child);
    let _ = exchange.join();
    Ok(End::Cancelled)
}

/// Só uma vez em trânsito. Uma troca de lugar invalida a vez antes de pedir outra.
fn transfer(
    mut replies: impl Read,
    orders: &Mutex<Option<ChildStdin>>,
    outlet: &Outlet,
    waiting: &AtomicBool,
) -> io::Result<End> {
    let mut turn: Option<Turn> = None;
    loop {
        match Reply::receive(&mut replies)? {
            Reply::End(end) => return Ok(end),
            Reply::Chosen(area) => {
                waiting.store(false, Ordering::Release);
                drop(turn);
                outlet.chosen(area);
            }
            Reply::Frame { key, time, bytes } => {
                let Some(slot) = turn else {
                    return Ok(End::Failed);
                };
                slot.give(Coded {
                    key,
                    at: capture::instant(time),
                    bytes,
                });
            }
        }
        let Some(slot) = outlet.turn() else {
            return Ok(End::Cancelled);
        };
        let request = Request {
            key: slot.key,
            quality: slot.quality,
        };
        turn = Some(slot);
        let mut guard = orders.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(pipe) = guard.as_mut() else {
            return Ok(End::Cancelled);
        };
        request.send(pipe)?;
    }
}

struct Remote(Receiver<Request>);

fn send(reply: &Reply) -> Result<(), End> {
    reply
        .send(&mut BufWriter::new(io::stdout().lock()))
        .map_err(|_| End::Failed)
}

impl Feed for Remote {
    type Slot = ();

    fn chosen(&self, area: Option<Area>) -> Result<(), End> {
        send(&Reply::Chosen(area))
    }

    fn turn(&self) -> Option<(Self::Slot, Request)> {
        self.0.recv().ok().map(|request| ((), request))
    }

    fn give(&self, (): (), frame: Coded) -> Result<(), End> {
        // O contador é comum aos dois processos. O tempo no pipe conta para a idade.
        let ticks = i64::try_from(frame.at.elapsed().as_nanos() / 100).map_err(|_| End::Failed)?;
        let time = capture::now().saturating_sub(ticks);
        send(&Reply::Frame {
            key: frame.key,
            time,
            bytes: frame.bytes,
        })
    }
}

/// Executado exclusivamente pelo auxiliar, sem janela ou captura ao iniciar.
pub fn run() -> bool {
    if std::env::args_os()
        .skip(1)
        .ne([std::ffi::OsString::from(ARG)])
        || io::stdin().is_terminal()
        || io::stdout().is_terminal()
    {
        return false;
    }
    let Ok(parent) = pipe::parent(&mut io::stdin().lock()) else {
        return false;
    };
    know_dpi();
    if !library::start_com() {
        return send(&Reply::End(End::Unsupported)).is_ok();
    }
    let line = Arc::new(Line::default());
    let (tx, rx) = sync_channel(1);
    let stop = line.clone();
    let reader = Builder::new().name("pedidos".into()).spawn(move || {
        let mut input = io::stdin().lock();
        while let Ok(request) = Request::receive(&mut input) {
            if tx.try_send(request).is_err() {
                break;
            }
        }
        // Até se o painel morrer sem mensagem, soltar a captura e fechar o seletor.
        // O prazo cobre um driver travado, inclusive se o painel não puder nos parar.
        let deadline = Builder::new().spawn(|| {
            thread::sleep(TIMEOUT);
            process::exit(1);
        });
        if deadline.is_err() {
            process::exit(1);
        }
        drop(tx);
        stop.stop();
    });
    if reader.is_err() {
        return send(&Reply::End(End::Failed)).is_ok();
    }
    let result = share::show(&Remote(rx), &line, parent);
    line.finish();
    send(&Reply::End(result.err().unwrap_or(End::Cancelled))).is_ok()
}
