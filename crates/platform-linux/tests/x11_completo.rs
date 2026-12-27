//! O caminho inteiro em X11: dois servidores Xvfb fazendo o papel de dois computadores, a janela de
//! ensaio como aplicativo de destino, e a morte abrupta do processo que opera a entrada.

#![cfg(target_os = "linux")]

mod apoio;

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use apoio::janela::LabWindow;
use apoio::x::{App, CODE_A, CODE_F8, CODE_SHIFT, Client, Got, Hands, Server};
use apoio::{A, Boxed, F8, SHIFT, recorder, report, until};
use kkvm_guard::{Captured, ExitCause, Gate, GateReader, Totals};
use kkvm_input_flow::{Edge, Outbound, SendPolicy};
use kkvm_platform::{Cancel, CaptureOptions, Phase, Purpose, ScrollUnit};
use kkvm_platform_linux::detect::Environment;
use kkvm_receiver::{Limits, Receiver, Status};
use kkvm_wire::{Packet, PointerMode, StopReason};
use x11rb::protocol::xproto::{ConnectionExt as _, GrabStatus, InputFocus};

/// Liga a captura de um computador à aplicação no outro, sem rede no meio.
struct Pipe {
    reader: GateReader,
    outbound: Outbound,
    receiver: Receiver<Boxed>,
    start: Instant,
    last: Totals,
}

impl Pipe {
    fn deliver(&mut self, packet: Packet) {
        let bytes = packet.encode().unwrap();
        let now = self.start.elapsed();
        self.receiver.alive(now, Duration::ZERO);
        self.receiver
            .packet(now, packet.body.lane(), bytes.as_slice())
            .unwrap();
    }

    fn pump(&mut self) {
        let mut captured = Vec::new();
        self.reader.drain(&mut |c| captured.push(c));
        for item in captured {
            let (at, edge) = match item {
                Captured::Engaged => continue,
                Captured::Motion(at) => (at, None),
                Captured::Key { key, phase, at } => (at, Some(Edge::Key { key, phase })),
                Captured::Button { button, phase, at } => {
                    (at, Some(Edge::Button { button, phase }))
                }
                Captured::Scroll { dx, dy, unit, at } => (at, Some(Edge::Scroll { dx, dy, unit })),
            };
            let (dx, dy) = at.since(self.last);
            self.last = at;
            self.outbound.move_by(dx, dy);
            if let Some(edge) = edge {
                let packet = self.outbound.edge(edge);
                self.deliver(packet);
            }
        }
        if let Some(packet) = self.outbound.poll_motion(self.start.elapsed()) {
            self.deliver(packet);
        }
    }
}

#[test]
fn um_computador_controla_o_outro() {
    let (Some(a), Some(b)) = (Server::start(), Server::start()) else {
        return;
    };
    let window = LabWindow::open(&[("DISPLAY", &b.display)], &["--sem-moldura"]);
    window.until("pronta");
    // Sem gerenciador de janelas ninguém dá o foco, então o teste dá.
    let desk = b.client();
    until("foco na janela de ensaio", || {
        let windows = desk.windows();
        windows
            .iter()
            .filter(|(_, width)| *width > 1)
            .any(|(id, _)| {
                let asked = desk.conn.set_input_focus(InputFocus::PARENT, *id, 0u32);
                asked.unwrap().check().is_ok()
            })
    });
    window.until("foco 1");

    let (local, hands) = (App::on(&a), Hands::on(&a));
    let (gate, reader) = Gate::new(F8);
    gate.accept_proof();
    assert!(gate.engage());
    let mut capture = a.platform().capture().unwrap();
    let options = CaptureOptions {
        purpose: Purpose::Control,
        exit_key: F8,
    };
    capture.start(options, gate.clone()).unwrap();
    let mut injector = b.platform().injector(&Cancel::default()).unwrap();
    injector.monitors();
    injector.move_to(0, 0, 0).unwrap();
    let start = Instant::now();
    let mut pipe = Pipe {
        reader,
        outbound: Outbound::new(1, PointerMode::Relative, SendPolicy::default()),
        receiver: Receiver::open(
            1,
            PointerMode::Relative,
            Boxed(injector),
            Limits::default(),
            start.elapsed(),
        ),
        start,
        last: Totals::default(),
    };
    until("cursor local escondido e preso", || {
        local.client.try_keyboard() == GrabStatus::ALREADY_GRABBED
    });
    local.received();

    hands.motion(40, 30);
    hands.press(CODE_SHIFT);
    hands.press(CODE_A);
    hands.release(CODE_A);
    hands.release(CODE_SHIFT);
    hands.button(3, true);
    hands.button(3, false);
    until("ponteiro do outro computador", || {
        pipe.pump();
        desk.pointer() == (40, 30) && pipe.receiver.counters().edges == 6
    });
    let seen = window.until("botao Right sobe");
    for line in [
        "tecla ShiftLeft desce 0",
        "tecla KeyA desce 0 \"A\"",
        "tecla KeyA sobe 0",
        "tecla ShiftLeft sobe 0",
        "botao Right desce 40.0 30.0",
        "botao Right sobe 40.0 30.0",
    ] {
        assert!(
            seen.iter().any(|l| l.starts_with(line)),
            "faltou {line:?} em {seen:?}"
        );
    }
    assert!(
        local.received().is_empty(),
        "nada disso apareceu em quem controla"
    );

    // Uma tecla mantida repete no destino, e a saída a solta.
    hands.press(CODE_A);
    until("tecla mantida", || {
        pipe.pump();
        pipe.receiver.held_count() == 1
    });
    window.until("tecla KeyA desce 1");
    hands.press(CODE_F8);
    until("saída", || gate.exit_cause() == Some(ExitCause::ExitKey));
    pipe.receiver.close(StopReason::ControllerExit);
    assert!(matches!(pipe.receiver.status(), Status::Closed(_)));
    window.until("tecla KeyA sobe");
    assert!(!desk.key_down(CODE_A));
    until("uso local de volta", || {
        local.client.try_keyboard() == GrabStatus::SUCCESS
    });
    local.client.ungrab();
    hands.release(CODE_A);
    hands.release(CODE_F8);
    capture.stop();
}

#[test]
fn rolagem_e_texto_chegam_ao_aplicativo() {
    let Some(server) = Server::start() else {
        return;
    };
    let window = LabWindow::open(&[("DISPLAY", &server.display)], &["--sem-moldura"]);
    window.until("pronta");
    let desk = server.client();
    let mut injector = server.platform().injector(&Cancel::default()).unwrap();
    injector.monitors();
    injector.move_to(0, 0, 0).unwrap();
    injector.move_by(50 * 256, 50 * 256).unwrap();
    injector.flush().unwrap();
    until("ponteiro sobre a janela", || desk.pointer() == (50, 50));
    window.until("ponteiro 50.0 50.0");
    injector.scroll(0, 120, ScrollUnit::Notch120).unwrap();
    injector.scroll(-240, 0, ScrollUnit::Notch120).unwrap();
    injector.scroll(0, -120, ScrollUnit::Notch120).unwrap();
    injector.flush().unwrap();
    let seen = window.until("roda linhas 0 -1");
    let wheel: Vec<_> = seen.iter().filter(|l| l.starts_with("roda")).collect();
    // A biblioteca da janela conta a descida e a soltura de cada botão de rolagem, venham do XTEST
    // de quem vierem: todo entalhe aparece duas vezes.
    assert_eq!(wheel.len(), 2 * 4 - 1, "{wheel:?}");
    assert_eq!(
        wheel.into_iter().step_by(2).collect::<Vec<_>>(),
        [
            "roda linhas 0 1",
            "roda linhas 1 0",
            "roda linhas 1 0",
            "roda linhas 0 -1"
        ],
        "positivo para cima; a horizontal segue o sinal da biblioteca de janelas"
    );
}

const VICTIM: &str = "KKVM_TESTE_VITIMA";

/// Processo que opera a entrada e nunca termina sozinho. Só roda quando o teste seguinte o chama.
#[test]
#[ignore = "auxiliar do teste de morte do processo"]
fn vitima() {
    let Ok(display) = std::env::var(VICTIM) else {
        return;
    };
    let platform = kkvm_platform_linux::open(Environment {
        display: Some(display),
        ..Environment::default()
    });
    let (tap, log) = recorder();
    let mut capture = platform.capture().unwrap();
    let options = CaptureOptions {
        purpose: Purpose::Control,
        exit_key: F8,
    };
    capture.start(options, tap).unwrap();
    log.engaged();
    let mut injector = platform.injector(&Cancel::default()).unwrap();
    injector.key(SHIFT, Phase::Down, false).unwrap();
    injector.key(A, Phase::Down, false).unwrap();
    injector.button(1, Phase::Down).unwrap();
    injector.flush().unwrap();
    let mut out = std::io::stdout();
    writeln!(out, "presa").and_then(|()| out.flush()).unwrap();
    std::thread::sleep(Duration::from_secs(60));
}

/// Mata sem aviso o processo que prende a entrada daqui e segura teclas aplicadas.
fn kill_victim(display: &str, witness: &Client) -> Duration {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "vitima", "--ignored", "--nocapture"])
        .env(VICTIM, display)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let output = BufReader::new(child.stdout.take().unwrap());
    let ready = output
        .lines()
        .map_while(Result::ok)
        .any(|line| line.ends_with("presa"));
    assert!(ready, "a vítima não chegou a prender a entrada");
    assert_eq!(witness.try_keyboard(), GrabStatus::ALREADY_GRABBED);
    assert_eq!(witness.try_pointer(), GrabStatus::ALREADY_GRABBED);
    let start = Instant::now();
    child.kill().unwrap();
    until("teclado livre depois da morte", || {
        witness.try_keyboard() == GrabStatus::SUCCESS
    });
    let spent = start.elapsed();
    child.wait().unwrap();
    witness.assert_free();
    spent
}

#[test]
fn morte_do_processo_devolve_o_uso_local_e_deixa_teclas_orfas() {
    let Some(server) = Server::start() else {
        return;
    };
    let (app, hands) = (App::on(&server), Hands::on(&server));
    let spent = (0..5)
        .map(|_| {
            let spent = kill_victim(&server.display, &app.client);
            // O servidor não solta o que o XTEST pressionou: quem cuida disso é outro processo,
            // pelo próprio contrato.
            assert!(app.client.key_down(CODE_A) && app.client.key_down(CODE_SHIFT));
            assert_eq!(app.client.buttons(), 1);
            let mut nurse = server.platform().injector(&Cancel::default()).unwrap();
            nurse.key(A, Phase::Up, false).unwrap();
            nurse.key(SHIFT, Phase::Up, false).unwrap();
            nurse.button(1, Phase::Up).unwrap();
            nurse.flush().unwrap();
            until("teclas órfãs soltas", || {
                !app.client.key_down(CODE_A)
                    && !app.client.key_down(CODE_SHIFT)
                    && app.client.buttons() == 0
            });
            spent
        })
        .collect();
    report("X11, morte do processo até o teclado livre", spent);
    app.received();
    hands.tap(CODE_A);
    assert_eq!(
        app.until(Got::Release(CODE_A)),
        [Got::Press(CODE_A), Got::Release(CODE_A)],
        "o uso local voltou por inteiro"
    );
}

/// A pessoa também desfaz uma tecla órfã apertando e soltando a mesma tecla.
#[test]
fn tecla_orfa_sai_com_a_tecla_fisica() {
    let Some(server) = Server::start() else {
        return;
    };
    let (app, hands) = (App::on(&server), Hands::on(&server));
    kill_victim(&server.display, &app.client);
    assert!(app.client.key_down(CODE_SHIFT));
    hands.tap(CODE_SHIFT);
    assert!(!app.client.key_down(CODE_SHIFT));
}
