//! O processo de entrada sobre um computador simulado. A bancada é quem usa esse computador.

use std::io::BufReader;
use std::net::TcpStream;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use kkvm_lab::{Action, Desk};
use kkvm_lan_sim::{BENCH, Edge, FromHands, ToHands, hear, key, say, script};
use kkvm_platform::{Held, Phase};

/// Intervalo entre teclas: 500 por segundo, muito acima de qualquer pessoa.
const PACE: Duration = Duration::from_millis(2);

fn main() {
    let bench = std::env::var(BENCH).expect("endereço da bancada");
    let bench = TcpStream::connect(bench).expect("bancada");
    let mut asks = BufReader::new(bench.try_clone().expect("bancada"));
    let bench = Arc::new(Mutex::new(bench));
    let tell = move |message: &FromHands| {
        let bench = bench.lock().unwrap_or_else(PoisonError::into_inner);
        // A bancada fecha a conversa quando não quer saber de mais nada.
        let _ = say(&*bench, message);
    };

    let desk = Desk::new();
    let (hands, answer) = (desk.clone(), tell.clone());
    std::thread::spawn(move || {
        while let Ok(Some(ask)) = hear(&mut asks) {
            act(&hands, ask);
            answer(&FromHands::Done);
        }
    });

    kkvm_agent::serve_stdio(desk.platform(), || std::process::abort()).expect("painel");
    tell(&FromHands::Over {
        edges: Edge::seen(desk.seen()),
        pressed: desk.pressed().len(),
    });
}

fn act(desk: &Desk, ask: ToHands) {
    match ask {
        ToHands::Tap(usage) => desk.tap(key(usage)),
        ToHands::Button(button, down) => {
            let phase = if down { Phase::Down } else { Phase::Up };
            desk.hold(Held::Button(button), phase);
        }
        ToHands::Play { seed, edges } => {
            for action in script(seed, edges) {
                desk.act(action);
                if matches!(action, Action::Key(..) | Action::Button(..)) {
                    std::thread::sleep(PACE);
                }
            }
        }
    }
}
