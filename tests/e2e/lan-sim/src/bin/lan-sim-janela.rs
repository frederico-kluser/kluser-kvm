//! O programa de mesa sem monitor: o motor e as telas de verdade, operados pela bancada.
//!
//! Uso: `lan-sim-janela <nome do computador> <processo de entrada>`

use std::io::{BufReader, stdin, stdout};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{TryRecvError, channel};
use std::time::{Duration, Instant};

use kkvm_engine::{Config, Installed};
use kkvm_lan_sim::{FromWindow, ToWindow, hear, say};
use kkvm_workbench::window::Window;
use kkvm_workbench::{Computer, PATIENCE};

fn main() {
    let mut args = std::env::args().skip(1);
    let name = args.next().expect("nome do computador");
    let agent = args.next().expect("processo de entrada");
    let (computer, config) = Computer::new(&name);
    let mut window = Window::open(Config {
        launcher: Box::new(Installed(agent.into())),
        ..config
    });

    let (send, asks) = channel::<ToWindow>();
    std::thread::spawn(move || {
        let mut input = BufReader::new(stdin());
        while let Ok(Some(ask)) = hear(&mut input) {
            if send.send(ask).is_err() {
                return;
            }
        }
    });

    let mut pending: Option<(ToWindow, Instant)> = None;
    #[cfg(unix)]
    let mut measuring = false;
    loop {
        window.turn();
        if pending.is_none() {
            pending = match asks.try_recv() {
                Ok(ask) => Some((ask, Instant::now() + PATIENCE)),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return,
            };
        }
        if let Some((ask, deadline)) = &pending {
            #[cfg(unix)]
            if matches!(ask, ToWindow::Measure) {
                measuring = true;
            }
            let answer = match attempt(&mut window, &computer, ask) {
                None if Instant::now() >= *deadline => Some(FromWindow::Late(window.texts())),
                answer => answer,
            };
            if let Some(answer) = answer {
                say(stdout(), &answer).expect("bancada");
                pending = None;
            }
        }
        // A bancada comum acelera os cliques. Para medir o repouso, desenhe
        // periodicamente e acorde na hora se a bancada pedir alguma coisa.
        #[cfg(unix)]
        if measuring && pending.is_none() {
            match asks.recv_timeout(Duration::from_millis(100)) {
                Ok(ask) => pending = Some((ask, Instant::now() + PATIENCE)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            }
            continue;
        }
        std::thread::sleep(Duration::from_millis(4));
    }
}

/// Faz o que foi pedido, se já for possível.
fn attempt(window: &mut Window, computer: &Computer, ask: &ToWindow) -> Option<FromWindow> {
    let done = match ask {
        #[cfg(unix)]
        ToWindow::Measure => return Some(FromWindow::Usage(kkvm_lan_sim::Sample::now())),
        ToWindow::See(text) => window.shows(text),
        ToWindow::Miss(text) => !window.shows(text),
        ToWindow::Click(name) => window.click(name),
        ToWindow::Write(name, text) => window.write(name, text),
        ToWindow::Read => return Some(FromWindow::Texts(window.texts())),
        ToWindow::Network(connected) => {
            computer.network.store(*connected, Ordering::Relaxed);
            true
        }
        ToWindow::Choose => {
            let asking = computer.projector.is_asking();
            if asking {
                computer.show(0);
            }
            asking
        }
    };
    done.then_some(FromWindow::Done)
}
