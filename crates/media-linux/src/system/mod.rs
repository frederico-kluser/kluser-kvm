//! O processo da imagem, visto do lado da janela.

mod helper;
mod memory;
mod show;
mod watch;

use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use kkvm_media::{Closer, End, Format, Outlet, Reel, Studio};

use crate::protocol::{Able, Event, Piece, Task, receive};
use helper::Helper;

/// A primeira pergunta pode esperar o GStreamer catalogar os módulos instalados.
const PATIENCE: Duration = Duration::from_secs(30);

/// Como o carregador do sistema termina um programa a que falta uma biblioteca.
const NO_LIBRARY: i32 = 127;

/// A imagem neste computador. Nada roda até alguém perguntar o que ele consegue.
pub fn studio() -> Arc<dyn Studio> {
    installed()
}

/// O que falta instalar para mostrar e ver telas, pronto para a pessoa ler. `None` se nada falta. Demora como
/// [`Studio::encodes`].
pub fn missing() -> Option<String> {
    installed().missing()
}

fn installed() -> Arc<Linux> {
    static ONE: OnceLock<Arc<Linux>> = OnceLock::new();
    let new = || {
        // O processo da imagem é instalado ao lado deste.
        let here = std::env::current_exe().unwrap_or_default();
        Arc::new(Linux::new(Setup {
            program: here.with_file_name("kluser-kvm-imagem"),
            vars: Vec::new(),
            log: Stdio::null,
        }))
    };
    ONE.get_or_init(new).clone()
}

/// Como abrir o processo da imagem.
pub struct Setup {
    /// Onde ele está.
    pub program: PathBuf,
    /// Variáveis além das deste processo. Os ensaios usam uma sessão só deles.
    pub vars: Vec<(OsString, OsString)>,
    /// Para onde vai o que ele escreve sobre falhas. O programa instalado descarta.
    pub log: fn() -> Stdio,
}

/// Mostra e assiste pelo processo da imagem.
pub struct Linux {
    setup: Setup,
    able: OnceLock<Able>,
}

impl Linux {
    /// Não abre nada.
    pub fn new(setup: Setup) -> Self {
        Self {
            setup,
            able: OnceLock::new(),
        }
    }

    /// O que falta instalar, para a pessoa ler.
    pub fn missing(&self) -> Option<String> {
        let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
        crate::missing::describe(&self.able().lacks, &release)
    }

    /// Pergunta uma vez só.
    fn able(&self) -> &Able {
        self.able.get_or_init(|| {
            self.ask().unwrap_or_else(|lack| Able {
                lacks: vec![lack],
                ..Able::default()
            })
        })
    }

    fn ask(&self) -> Result<Able, Piece> {
        let started = self.start(Task::Probe, Stdio::null());
        let (helper, mut link) = started.map_err(|_| Piece::Helper)?;
        let _ = link.set_read_timeout(Some(PATIENCE));
        match receive(&mut link) {
            Ok(Event::Able(able)) => Ok(able),
            _ if helper.ended_with(NO_LIBRARY) => Err(Piece::Gstreamer),
            _ => Err(Piece::Helper),
        }
    }

    fn start(
        &self,
        task: Task,
        output: Stdio,
    ) -> io::Result<(Helper, std::os::unix::net::UnixStream)> {
        Helper::start(&self.setup, task, output)
    }
}

impl Studio for Linux {
    fn encodes(&self) -> Vec<Format> {
        self.able().encodes.clone()
    }

    fn decodes(&self) -> Vec<Format> {
        self.able().decodes.clone()
    }

    fn share(&self, format: Format, outlet: Outlet) -> Closer {
        match self.start(Task::Show(format), Stdio::null()) {
            Ok((helper, link)) => show::run(helper, link, outlet),
            Err(_) => {
                outlet.end(End::Unsupported);
                Closer::new(|| {})
            }
        }
    }

    fn watch(&self, format: Format, reel: Reel) {
        // Sem o processo ou a memória, largar o `reel` conta que a imagem falhou.
        let Ok((memory, output)) = memory::Memory::new() else {
            return;
        };
        if let Ok((helper, link)) = self.start(Task::Open(format), output) {
            std::thread::spawn(move || {
                let _ = watch::run(link, &memory, &reel);
                helper.stop();
            });
        }
    }
}

/// O relógio que os dois processos têm em comum.
pub mod clock {
    use std::time::{Duration, Instant};

    use rustix::time::{ClockId, clock_gettime};

    /// Nanossegundos desde que o computador ligou, sem contar o tempo suspenso.
    pub fn now() -> u64 {
        let now = clock_gettime(ClockId::Monotonic);
        now.tv_sec as u64 * 1_000_000_000 + now.tv_nsec as u64
    }

    /// Para mandar um instante ao outro processo.
    pub fn from_instant(at: Instant) -> u64 {
        let age = Instant::now().saturating_duration_since(at);
        now().saturating_sub(age.as_nanos() as u64)
    }

    /// O instante que o outro processo mandou. Um que ainda não chegou vira agora.
    pub fn to_instant(at: u64) -> Instant {
        let age = Duration::from_nanos(now().saturating_sub(at));
        let now = Instant::now();
        now.checked_sub(age).unwrap_or(now)
    }

    #[cfg(test)]
    #[test]
    fn um_instante_vai_e_volta() {
        let at = Instant::now() - Duration::from_millis(40);
        let back = to_instant(from_instant(at));
        // O escalonador pode parar o teste entre as duas leituras, então só a ordem é certa.
        assert!(back <= Instant::now());
        assert!(back + Duration::from_secs(5) > at);
        assert!(to_instant(u64::MAX) <= Instant::now());
    }
}
