use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use kkvm_ipc::{Event, Frames, Order, frame};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

/// Pedidos à espera do pipe. Um processo que não lê tantos parou.
const DEPTH: usize = 1_024;

/// Tempo para o processo terminar sozinho depois de fechar a saída.
const FAREWELL: Duration = Duration::from_secs(2);

/// Processo recém-iniciado.
pub struct Spawned {
    /// Entrada dele.
    pub orders: Box<dyn Write + Send>,
    /// Saída dele.
    pub events: Box<dyn Read + Send>,
    /// Derruba na hora.
    pub kill: Box<dyn FnMut() + Send>,
}

/// Como iniciar o processo que opera a entrada.
pub trait Launcher: Send {
    /// Inicia um processo novo.
    fn launch(&self) -> io::Result<Spawned>;
}

/// O programa instalado junto com este.
pub struct Installed(pub PathBuf);

impl Launcher for Installed {
    fn launch(&self) -> io::Result<Spawned> {
        let mut command = Command::new(&self.0);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            /// Sem janela de console.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            std::os::windows::process::CommandExt::creation_flags(&mut command, CREATE_NO_WINDOW);
        }
        let mut child = command.spawn()?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(io::ErrorKind::BrokenPipe.into());
        };
        let child = Arc::new(Mutex::new(child));
        let killed = Arc::clone(&child);
        Ok(Spawned {
            orders: Box::new(stdin),
            events: Box::new(Output { stdout, child }),
            kill: Box::new(move || {
                // Já ter terminado não é problema.
                let _ = lock(&killed).kill();
            }),
        })
    }
}

fn lock(child: &Mutex<Child>) -> std::sync::MutexGuard<'_, Child> {
    child.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Saída do processo. Quando acaba, recolhe o processo para não deixar resto no sistema.
struct Output {
    stdout: ChildStdout,
    child: Arc<Mutex<Child>>,
}

impl Read for Output {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.stdout.read(buffer)
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        let deadline = Instant::now() + FAREWELL;
        while let Ok(None) = lock(&self.child).try_wait() {
            if Instant::now() >= deadline {
                let mut child = lock(&self.child);
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// Conversa com um processo. Soltar fecha a entrada dele, e ele termina devolvendo tudo.
pub(crate) struct Worker {
    orders: SyncSender<Order>,
    events: UnboundedReceiver<Event>,
    kill: Box<dyn FnMut() + Send>,
}

impl Worker {
    pub fn start(launcher: &dyn Launcher) -> io::Result<Self> {
        let Spawned {
            mut orders,
            events: output,
            kill,
        } = launcher.launch()?;
        let (sender, queue) = sync_channel::<Order>(DEPTH);
        std::thread::spawn(move || {
            for order in queue {
                let sent = orders
                    .write_all(&frame(&order))
                    .and_then(|()| orders.flush());
                if sent.is_err() {
                    return;
                }
            }
        });
        let (heard, events) = unbounded_channel();
        std::thread::spawn(move || {
            let mut output = output;
            let mut frames = Frames::default();
            let mut chunk = [0; 4_096];
            loop {
                match output.read(&mut chunk) {
                    Ok(0) => return,
                    Ok(n) => frames.push(&chunk[..n]),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => return,
                }
                loop {
                    match frames.pop() {
                        Ok(Some(event)) => {
                            // Ninguém mais escuta: segue lendo para o processo nunca travar no pipe.
                            let _ = heard.send(event);
                        }
                        Ok(None) => break,
                        Err(_) => return,
                    }
                }
            }
        });
        Ok(Self {
            orders: sender,
            events,
            kill,
        })
    }

    /// Pede algo. Devolve falso se o processo não está lendo.
    pub fn send(&self, order: Order) -> bool {
        self.orders.try_send(order).is_ok()
    }

    /// O que o processo informou, ou `None` quando ele terminou. Pode ser cancelada.
    pub async fn next(&mut self) -> Option<Event> {
        self.events.recv().await
    }

    pub fn kill(&mut self) {
        (self.kill)();
    }
}
