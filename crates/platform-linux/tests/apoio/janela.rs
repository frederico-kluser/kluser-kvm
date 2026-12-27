//! A janela de ensaio do projeto, como aplicativo de destino.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use super::PATIENCE;

pub struct LabWindow {
    child: Child,
    lines: Receiver<String>,
}

impl LabWindow {
    /// Compila a janela, se preciso, e a abre no ambiente dado e em nenhum outro.
    pub fn open(vars: &[(&str, &str)], args: &[&str]) -> Self {
        // O teste já roda dentro do cargo, com as dependências baixadas.
        let built = Command::new(env!("CARGO"))
            .args(["build", "--quiet", "--locked", "--offline"])
            .args(["--package", "kkvm-lab-window", "--message-format", "json"])
            .stderr(Stdio::inherit())
            .output()
            .unwrap();
        assert!(built.status.success(), "a janela de ensaio não compilou");
        let messages = String::from_utf8(built.stdout).unwrap();
        let program = messages
            .lines()
            .filter_map(|line| line.split("\"executable\":\"").nth(1)?.split('"').next())
            .next_back()
            .expect("caminho da janela de ensaio");
        let mut child = Command::new(program)
            .args(["--segundos", "60"])
            .args(args)
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .envs(vars.iter().copied())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let (sender, lines) = channel();
        std::thread::spawn(move || {
            for line in output.lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    return;
                }
            }
        });
        Self { child, lines }
    }

    /// Linhas até a primeira que começa com `prefix`, inclusive.
    pub fn until(&self, prefix: &str) -> Vec<String> {
        let deadline = Instant::now() + PATIENCE;
        let mut seen: Vec<String> = Vec::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) => {
                    let done = line.starts_with(prefix);
                    seen.push(line);
                    if done {
                        return seen;
                    }
                }
                Err(RecvTimeoutError::Timeout) => panic!("não veio {prefix:?}, só {seen:?}"),
                Err(RecvTimeoutError::Disconnected) => panic!("a janela fechou depois de {seen:?}"),
            }
        }
    }

    /// Se uma linha que começa com `prefix` vem a tempo. As outras são descartadas.
    pub fn sees(&self, prefix: &str, within: Duration) -> bool {
        let deadline = Instant::now() + within;
        let left = || deadline.saturating_duration_since(Instant::now());
        std::iter::from_fn(|| self.lines.recv_timeout(left()).ok())
            .any(|line| line.starts_with(prefix))
    }
}

impl Drop for LabWindow {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
