//! O processo de entrada sobre um computador simulado. A bancada é quem usa esse computador.

use std::io::BufReader;
use std::net::{Shutdown, TcpStream};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use kkvm_lab::{Action, Desk};
use kkvm_lan_sim::{BENCH, Edge, FromHands, ToHands, hear, key, say, script};
use kkvm_platform::{Held, Phase};

/// Intervalo entre teclas: 500 por segundo, muito acima de qualquer pessoa.
const PACE: Duration = Duration::from_millis(2);
/// Quanto a bancada pode demorar para ouvir a última mensagem.
const FAREWELL: Duration = Duration::from_secs(5);
/// Quanto esperar pelo que ainda não chegou. O que faltar aparece na conferência do fim.
const PATIENCE: Duration = Duration::from_secs(20);

fn main() {
    let bench = std::env::var(BENCH).expect("endereço da bancada");
    let last = TcpStream::connect(bench).expect("bancada");
    let mut asks = BufReader::new(last.try_clone().expect("bancada"));
    let bench = Arc::new(Mutex::new(last.try_clone().expect("bancada")));
    let tell = move |message: &FromHands| {
        let bench = bench.lock().unwrap_or_else(PoisonError::into_inner);
        // A bancada fecha a conversa quando não quer saber de mais nada.
        let _ = say(&*bench, message);
    };

    let person = Person {
        desk: Desk::new(),
        edges: Arc::default(),
    };
    let (hands, answer) = (person.clone(), tell.clone());
    let (listening, heard) = channel::<()>();
    std::thread::spawn(move || {
        #[cfg(windows)]
        let mut period = None;
        while let Ok(Some(ask)) = hear(&mut asks) {
            #[cfg(windows)]
            if matches!(ask, ToHands::Measure) && period.is_none() {
                period =
                    Some(kkvm_platform_windows::bench::request_period().expect("período de 1 ms"));
            }
            answer(&hands.act(ask));
        }
        drop(listening);
    });

    let platform = person.desk.platform();
    {
        #[cfg(target_os = "macos")]
        let _activity = {
            // A mesma prioridade da thread que atende o agente instalado.
            kkvm_platform_macos::be_interactive();
            kkvm_platform_macos::input_activity()
        };
        kkvm_agent::serve_stdio(platform, || std::process::abort()).expect("painel");
    }
    tell(&FromHands::Over {
        edges: person.look().clone(),
        pressed: person.desk.pressed().len(),
    });
    // Terminar aqui derrubaria a conversa, e no Windows a última mensagem se perderia com ela. A bancada fecha o
    // lado dela depois de ouvir.
    let _ = last.shutdown(Shutdown::Write);
    let _ = heard.recv_timeout(FAREWELL);
}

/// Quem usa o computador simulado, e o que já viu chegar aos aplicativos.
#[derive(Clone)]
struct Person {
    desk: Desk,
    edges: Arc<Mutex<Vec<Edge>>>,
}

impl Person {
    /// Descidas e subidas que os aplicativos receberam até agora.
    fn look(&self) -> MutexGuard<'_, Vec<Edge>> {
        let mut edges = self.edges.lock().unwrap_or_else(PoisonError::into_inner);
        edges.extend(Edge::seen(self.desk.seen()));
        edges
    }

    fn act(&self, ask: ToHands) -> FromHands {
        match ask {
            ToHands::Tap(usage) => self.desk.tap(key(usage)),
            ToHands::Button(button, down) => {
                let phase = if down { Phase::Down } else { Phase::Up };
                self.desk.hold(Held::Button(button), phase);
            }
            ToHands::Play { seed, edges } => {
                for action in script(seed, edges) {
                    self.desk.act(action);
                    if matches!(action, Action::Key(..) | Action::Button(..)) {
                        std::thread::sleep(PACE);
                    }
                }
            }
            ToHands::Measure => return FromHands::Usage(kkvm_lan_sim::Sample::now()),
            ToHands::Move(seconds) => {
                let start = Instant::now();
                let period = Duration::from_millis(1);
                let mut late = 0;
                for i in 0..seconds * 1_000 {
                    let due = start + period * i;
                    std::thread::sleep(due.saturating_duration_since(Instant::now()));
                    late += u32::from(due.elapsed() >= period);
                    self.desk.motion(256, 0);
                }
                std::thread::sleep(
                    Duration::from_secs(seconds.into()).saturating_sub(start.elapsed()),
                );
                return FromHands::Late(late);
            }
            ToHands::Check(count) => {
                let deadline = Instant::now() + PATIENCE;
                while self.desk.cursor() != (i64::from(count) * 256, 0) {
                    assert!(
                        Instant::now() < deadline,
                        "deslocamento acumulado divergente"
                    );
                    std::thread::sleep(PACE);
                }
            }
            ToHands::Await(count) => {
                let deadline = Instant::now() + PATIENCE;
                while self.look().len() < count && Instant::now() < deadline {
                    std::thread::sleep(PACE);
                }
            }
        }
        FromHands::Done
    }
}
