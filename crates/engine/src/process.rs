use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use kkvm_ipc::{Event, Frames, Order, frame};
#[cfg(unix)]
use tokio::net::unix::pipe::Receiver;
#[cfg(windows)]
use tokio::net::windows::named_pipe::NamedPipeServer as Receiver;

/// Pedidos à espera do pipe. Um processo que não lê tantos parou.
const DEPTH: usize = 1_024;

/// Tempo para o processo terminar sozinho depois de fechar a saída.
const FAREWELL: Duration = Duration::from_secs(2);

/// Processo recém-iniciado.
pub struct Spawned {
    /// Entrada dele.
    pub orders: Box<dyn Write + Send>,
    /// Saída dele.
    pub events: EventPipe,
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
        let (events, output) = EventPipe::open()?;
        let mut command = Command::new(&self.0);
        command
            .stdin(Stdio::piped())
            .stdout(output)
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            /// Sem janela de console.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            std::os::windows::process::CommandExt::creation_flags(&mut command, CREATE_NO_WINDOW);
        }
        let mut child = command.spawn()?;
        let Some(stdin) = child.stdin.take() else {
            return Err(io::ErrorKind::BrokenPipe.into());
        };
        let child = Arc::new(Mutex::new(child));
        let killed = Arc::clone(&child);
        Ok(Spawned {
            orders: Box::new(Input {
                stdin,
                _reap: Reap(child),
            }),
            events,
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

/// A thread que escreve fecha primeiro a entrada. Só depois pode aguardar
/// o processo, sempre fora da thread do motor. Os campos caem nessa ordem.
struct Input {
    stdin: ChildStdin,
    _reap: Reap,
}

impl Write for Input {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.stdin.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stdin.flush()
    }
}

struct Reap(Arc<Mutex<Child>>);

impl Drop for Reap {
    fn drop(&mut self) {
        let deadline = Instant::now() + FAREWELL;
        loop {
            let mut child = lock(&self.0);
            if !matches!(child.try_wait(), Ok(None)) {
                return;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
            // A ordem de encerramento imediato não espera o prazo acima.
            drop(child);
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// Conversa com um processo. Soltar fecha a entrada dele, e ele termina devolvendo tudo.
pub(crate) struct Worker {
    orders: SyncSender<Order>,
    stopping: bool,
    events: EventPipe,
    kill: Box<dyn FnMut() + Send>,
}

impl Worker {
    pub fn start(launcher: &dyn Launcher) -> io::Result<Self> {
        let Spawned {
            mut orders,
            events,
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
        Ok(Self {
            orders: sender,
            stopping: false,
            events,
            kill,
        })
    }

    /// Depois de Stop, só resta ler o diário de solturas e o fim do processo.
    /// Um pacote atrasado não pode provocar o encerramento forçado por encontrar
    /// a entrada já fechada enquanto essas confirmações ainda estão a caminho.
    pub fn send(&mut self, order: Order) -> bool {
        if self.stopping {
            return true;
        }
        self.stopping = matches!(order, Order::Stop(_));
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

/// Saída do agente. O motor espera por ela junto com os sockets, sem
/// acordar outra thread nem copiar cada evento para uma fila intermediária.
pub struct EventPipe {
    output: Receiver,
    frames: Frames,
    #[cfg(windows)]
    connected: bool,
}

impl EventPipe {
    /// Abre as duas pontas dentro do runtime do motor. Só a ponta de
    /// escrita passa ao agente, como um stdout bloqueante comum.
    pub fn open() -> io::Result<(Self, io::PipeWriter)> {
        #[cfg(unix)]
        let (output, writer) = {
            let (reader, writer) = io::pipe()?;
            (Receiver::from_owned_fd(reader.into())?, writer)
        };
        #[cfg(windows)]
        let (output, writer) = Self::windows_pair()?;
        Ok((
            Self {
                output,
                frames: Frames::default(),
                #[cfg(windows)]
                connected: false,
            },
            writer,
        ))
    }

    // No Windows, um pipe anônimo não oferece leitura sobreposta. Damos
    // nome só durante a abertura das pontas no pai. Se uma delas estiver
    // ocupada, não inicie o agente. Nunca há reconexão nem cliente remoto.
    #[cfg(windows)]
    fn windows_pair() -> io::Result<(Receiver, io::PipeWriter)> {
        use std::os::windows::{fs::OpenOptionsExt, io::OwnedHandle};
        use tokio::net::windows::named_pipe::ServerOptions;

        let nonce = u128::from_ne_bytes(kkvm_identity::random());
        let name = format!(r"\\.\pipe\kkvm-{nonce:032x}");
        let reader = ServerOptions::new()
            .first_pipe_instance(true)
            .max_instances(1)
            .reject_remote_clients(true)
            .access_outbound(false)
            .create(&name)?;
        let writer = std::fs::File::options()
            .write(true)
            .security_qos_flags(0) // SECURITY_ANONYMOUS
            .open(name)?;
        Ok((reader, OwnedHandle::from(writer).into()))
    }

    async fn recv(&mut self) -> Option<Event> {
        #[cfg(windows)]
        if !self.connected {
            self.output.connect().await.ok()?;
            self.connected = true;
        }
        loop {
            if let Some(event) = self.frames.pop().ok()? {
                return Some(event);
            }
            // O select pode cancelar esta espera. Cada trecho lido já
            // estará em frames quando a próxima espera começar.
            self.output.readable().await.ok()?;
            let mut chunk = [0; 4_096];
            match self.output.try_read(&mut chunk) {
                Ok(0) => return None,
                Ok(n) => self.frames.push(&chunk[..n]),
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) => {}
                Err(_) => return None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::timeout;

    #[tokio::test]
    async fn parar_e_a_ultima_ordem_mesmo_com_a_soltura_a_caminho() {
        use kkvm_ipc::Bytes;
        use kkvm_platform::{Held, KeyUsage};
        use kkvm_wire::{Lane, StopReason};

        let (orders, queue) = sync_channel(2);
        let (events, mut output) = EventPipe::open().unwrap();
        let mut worker = Worker {
            orders,
            stopping: false,
            events,
            kill: Box::new(|| panic!("o processo ainda está confirmando a soltura")),
        };
        let shift = Held::Key(KeyUsage::keyboard(0xe1));
        let stop = Order::Stop(StopReason::Revoked);
        assert!(worker.send(stop.clone()));
        assert_eq!(queue.try_recv().unwrap(), stop);
        let late = || Order::Packet(Lane::Input, Bytes(vec![1]));
        assert!(worker.send(late()));
        assert!(queue.try_recv().is_err());
        drop(queue);
        if !worker.send(late()) {
            worker.kill();
        }
        let released = Event::Holding(shift, false);
        output.write_all(&frame(&released)).unwrap();
        drop(output);
        assert_eq!(worker.next().await, Some(released));
        assert_eq!(worker.next().await, None);
    }

    #[test]
    fn o_processo_que_nao_sai_sozinho_e_recolhido() {
        const WAIT: &str = "KKVM_SIMULAR_AGENTE_PARADO";
        if std::env::var_os(WAIT).is_some() {
            // O processo filho fica esperando enquanto o pai mantém o pipe.
            let _ = std::io::Read::read_exact(&mut io::stdin(), &mut [0]);
            return;
        }

        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "process::tests::o_processo_que_nao_sai_sozinho_e_recolhido",
            ])
            .env(WAIT, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let _open = child.stdin.take().unwrap();
        let child = Arc::new(Mutex::new(child));
        let reap = Reap(child.clone());
        let (done, result) = sync_channel(1);
        std::thread::spawn(move || {
            drop(reap);
            done.send(()).unwrap();
        });
        result
            .recv_timeout(FAREWELL + Duration::from_secs(3))
            .unwrap();
        let status = lock(&child)
            .try_wait()
            .unwrap()
            .expect("processo ainda vivo");
        assert!(!status.success());
    }

    #[tokio::test]
    async fn cancelar_a_espera_conserva_a_mensagem_parcial_e_a_ordem() {
        let (mut events, mut output) = EventPipe::open().unwrap();
        let a = Event::Alive(7, 31);
        let b = Event::Alive(8, 33);
        let bytes = frame(&a);

        // O select do motor pode abandonar tanto a leitura do cabeçalho
        // quanto a do corpo quando chega outro comando.
        for part in [&bytes[..1], &bytes[1..4]] {
            output.write_all(part).unwrap();
            assert!(
                timeout(Duration::from_millis(10), events.recv())
                    .await
                    .is_err()
            );
        }
        output
            .write_all(&[&bytes[4..], &frame(&b)].concat())
            .unwrap();
        drop(output);
        assert_eq!(events.recv().await, Some(a));
        assert_eq!(events.recv().await, Some(b));
        assert_eq!(events.recv().await, None);
    }

    #[tokio::test]
    async fn o_substituto_nao_recebe_dados_do_agente_anterior() {
        let (mut previous, mut old) = EventPipe::open().unwrap();
        let (mut current, mut new) = EventPipe::open().unwrap();
        let first = Event::Alive(1, 9);
        let second = Event::Alive(2, 1);
        // Os dois podem enviar e terminar antes da primeira leitura.
        old.write_all(&frame(&first)).unwrap();
        new.write_all(&frame(&second)).unwrap();
        drop((new, old));
        timeout(Duration::from_secs(3), async {
            assert_eq!(current.recv().await, Some(second));
            assert_eq!(current.recv().await, None);
            assert_eq!(previous.recv().await, Some(first));
            assert_eq!(previous.recv().await, None);
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn um_quadro_invalido_encerra_sem_aceitar_os_seguintes() {
        let (mut events, mut output) = EventPipe::open().unwrap();
        output.write_all(&[0xff, 0xff]).unwrap();
        let _ = output.write_all(&frame(&Event::Alive(1, 4)));
        drop(output);
        assert_eq!(events.recv().await, None);
        assert_eq!(events.recv().await, None);
    }

    #[tokio::test]
    async fn fechar_o_pipe_no_meio_de_um_evento_encerra_a_leitura() {
        let (mut events, mut output) = EventPipe::open().unwrap();
        output.write_all(&frame(&Event::Alive(1, 4))[..3]).unwrap();
        drop(output);
        assert_eq!(events.recv().await, None);
    }
}
