//! Onde o laboratório roda: um espaço de rede, de arquivos e de processos só dele.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::network::{build, call, ip};
use crate::relay::NAME;
use crate::talk::Event;

/// Cópia deste programa que um usuário sem privilégio consegue abrir.
const PROGRAM: &str = "/run/lab/programa";

/// Começa de novo, com este argumento, dentro de espaços próprios. Quando este processo termina, o sistema mata
/// os outros e apaga as redes.
pub fn isolate(argument: &str) -> Result<(), String> {
    let status = fs::read_to_string("/proc/self/status").map_err(|e| e.to_string())?;
    let mut lines = status.lines();
    let user = lines.find_map(|l| l.strip_prefix("Uid:")).unwrap_or("");
    if user.split_whitespace().nth(1) != Some("0") {
        return Err("Criar espaços de rede pede root: sudo kkvm-wan-sim --rodar".into());
    }
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let status = Command::new("unshare")
        .args([
            "--net",
            "--mount",
            "--pid",
            "--fork",
            "--kill-child",
            "--mount-proc",
            "--",
        ])
        .arg(program)
        .arg(argument)
        .status()
        .map_err(|e| format!("unshare: {e}"))?;
    match status.success() {
        true => Ok(()),
        false => Err("Alguma cena não terminou como esperado.".into()),
    }
}

/// Monta tudo e passa pelas cenas.
pub fn run(scenes: fn() -> Result<(), String>) -> Result<(), String> {
    // Um espaço recém-criado só tem a interface interna, e desligada. Em qualquer outro há uma rede em uso.
    let up = call("ip", &["-o", "link", "show", "up"], "")?;
    if !up.trim().is_empty() {
        return Err("Este espaço de rede já está em uso. Rode com --rodar.".into());
    }
    let files = || {
        call(
            "mount",
            &["-t", "tmpfs", "-o", "mode=755", "laboratorio", "/run"],
            "",
        )?;
        fs::create_dir_all("/run/lab").map_err(|e| e.to_string())?;
        let program = std::env::current_exe().map_err(|e| e.to_string())?;
        fs::copy(program, PROGRAM).map_err(|e| e.to_string())?;
        let hosts = format!("127.0.0.1 localhost\n{} {NAME}\n", crate::network::SERVER);
        fs::write("/run/lab/hosts", hosts).map_err(|e| e.to_string())?;
        call("mount", &["--bind", "/run/lab/hosts", "/etc/hosts"], "")
    };
    files()?;
    ip("link set dev lo up")?;
    build()?;
    scenes()
}

/// Um dos computadores.
pub struct Side {
    child: Child,
    orders: ChildStdin,
    events: Receiver<(Instant, Event)>,
}

impl Side {
    pub fn start(space: &str) -> Result<Self, String> {
        let mut child = Command::new("ip")
            .args(["netns", "exec", space])
            .args([
                "setpriv",
                "--reuid=65534",
                "--regid=65534",
                "--clear-groups",
            ])
            .args(["--inh-caps=-all", "--bounding-set=-all", "--no-new-privs"])
            .args([PROGRAM, "--lado"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let orders = child.stdin.take().expect("entrada");
        let lines = BufReader::new(child.stdout.take().expect("saída")).lines();
        let (tell, events) = channel();
        std::thread::spawn(move || {
            for line in lines.map_while(Result::ok) {
                let event = serde_json::from_str(&line).expect("mensagem do computador");
                if tell.send((Instant::now(), event)).is_err() {
                    return;
                }
            }
        });
        let mut side = Self {
            child,
            orders,
            events,
        };
        match side.next(Duration::from_secs(10))? {
            (_, Event::Ready) => Ok(side),
            (_, other) => Err(format!("{other:?} em vez do começo")),
        }
    }

    pub fn tell(&mut self, order: &impl Serialize) -> Result<(), String> {
        let line = serde_json::to_string(order).map_err(|e| e.to_string())?;
        writeln!(self.orders, "{line}").map_err(|e| e.to_string())
    }

    /// O próximo acontecimento, e quando foi.
    pub fn next(&mut self, limit: Duration) -> Result<(Instant, Event), String> {
        let event = self.events.recv_timeout(limit);
        event.map_err(|_| format!("nada aconteceu em {limit:?}"))
    }

    /// Se nada mais acontece por um tempo.
    pub fn is_quiet(&mut self, time: Duration) -> bool {
        self.events.recv_timeout(time).is_err()
    }
}

impl Drop for Side {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
