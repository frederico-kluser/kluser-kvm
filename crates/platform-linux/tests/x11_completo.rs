//! O caminho inteiro em X11: dois servidores Xvfb fazendo o papel de dois computadores, a janela de
//! ensaio como aplicativo de destino, e a morte abrupta do processo que opera a entrada.

#![cfg(target_os = "linux")]

mod apoio;

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use apoio::janela::LabWindow;
use apoio::processo::{Agent, controlling};
use apoio::x::{
    App, CODE_A, CODE_F8, CODE_F9, CODE_SHIFT, Client, Got, HEIGHT, Hands, Saboteur, Server, WIDTH,
};
use apoio::{A, F8, SHIFT, recorder, report, until};
use kkvm_ipc::{Event, Order, Rehearsal};
use kkvm_platform::{Cancel, CaptureOptions, Held, Phase, Platform, Purpose, ScrollUnit};
use kkvm_platform_linux::detect::Environment;
use kkvm_wire::StopReason;
use x11rb::protocol::xproto::{ConnectionExt as _, GrabStatus, InputFocus};

/// O processo de verdade em cada servidor, do ensaio da tecla de saída ao controle em curso.
fn session(near: &Server, far: Box<dyn Platform>) -> (Agent, Agent) {
    let hands = Hands::on(near);
    controlling(
        near.platform(),
        far,
        |a| {
            a.saw(&Event::Rehearsal(Rehearsal::Listening));
            hands.tap(CODE_F8);
        },
        |_| {},
    )
}

#[test]
fn um_computador_controla_o_outro() {
    let (Some(near), Some(far)) = (Server::start(), Server::repeating()) else {
        return;
    };
    let window = LabWindow::open(&[("DISPLAY", &far.display)], &["--sem-moldura"]);
    window.until("pronta");
    // Sem gerenciador de janelas ninguém dá o foco, então o teste dá.
    let desk = far.client();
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
    Hands::on(&far).motion(-WIDTH, -HEIGHT);
    until("ponteiro no canto", || desk.pointer() == (0, 0));

    let (local, hands) = (App::on(&near), Hands::on(&near));
    let (a, b) = session(&near, far.platform());
    assert_eq!(local.client.try_keyboard(), GrabStatus::ALREADY_GRABBED);
    local.received();

    hands.motion(40, 30);
    hands.press(CODE_SHIFT);
    hands.tap(CODE_A);
    hands.release(CODE_SHIFT);
    hands.button(3, true);
    hands.button(3, false);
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
    assert_eq!(desk.pointer(), (40, 30));
    assert!(
        local.received().is_empty(),
        "nada disso apareceu em quem controla"
    );

    // Uma tecla mantida repete no destino, e a saída a solta.
    hands.press(CODE_A);
    window.until("tecla KeyA desce 1");
    hands.press(CODE_F8);
    window.until("tecla KeyA sobe");
    until("uso local de volta", || {
        local.client.try_keyboard() == GrabStatus::SUCCESS
    });
    local.client.ungrab();
    let (end_a, end_b) = (a.ended(), b.ended());
    for (end, by_peer) in [(end_a, false), (end_b, true)] {
        assert_eq!(end.reason, StopReason::ControllerExit);
        assert_eq!((end.by_peer, end.device), (by_peer, None));
        assert_eq!(end.tally.edges, 7);
    }
    assert_eq!((end_b.released, end_b.kept, end_b.failed), (1, 0, 0));
    assert!(!desk.key_down(CODE_A));
    hands.release(CODE_A);
    hands.release(CODE_F8);
    a.exits();
    b.exits();
}

/// Quem está na frente do computador controlado para com a própria tecla de saída, ou ao disputar uma
/// tecla que o outro mantém pressionada.
#[test]
fn quem_recebe_encerra_pelo_proprio_teclado() {
    for (code, reason, released) in [
        (CODE_F9, StopReason::ReceiverStop, 1),
        // A tecla já é da pessoa daqui, então não há o que soltar.
        (CODE_A, StopReason::LocalConflict, 0),
    ] {
        let (Some(near), Some(far)) = (Server::start(), Server::start()) else {
            return;
        };
        let (desk, hands) = (far.client(), Hands::on(&near));
        let (a, b) = session(&near, far.platform());
        hands.press(CODE_A);
        until("tecla mantida", || desk.key_down(CODE_A));
        let own = Hands::on(&far);
        own.press(code);
        let (end_a, end_b) = (a.ended(), b.ended());
        assert_eq!((end_a.reason, end_a.by_peer), (reason, true));
        assert_eq!((end_b.reason, end_b.by_peer), (reason, false));
        assert_eq!((end_b.released, end_b.failed), (released, 0));
        hands.release(CODE_A);
        a.exits();
        near.client().assert_free();
        b.exits();
        assert_eq!(desk.key_down(CODE_A), code == CODE_A, "{reason:?}");
        own.release(code);
        assert!(!desk.key_down(CODE_A), "nenhuma tecla sobra");
    }
}

/// Se o servidor de quem recebe recusa uma soltura, a sessão acaba dizendo que a tecla ficou, e o
/// processo que o painel abre em seguida insiste até ela sair.
#[test]
fn soltura_recusada_encerra_e_e_tentada_de_novo() {
    let (Some(near), Some(far)) = (Server::start(), Server::start()) else {
        return;
    };
    let (desk, hands) = (far.client(), Hands::on(&near));
    let saboteur = Saboteur::before(&far);
    let (a, b) = session(&near, saboteur.platform());
    hands.press(CODE_A);
    until("tecla mantida", || desk.key_down(CODE_A));
    saboteur.sabotage(true);
    hands.release(CODE_A);
    let (end_a, end_b) = (a.ended(), b.ended());
    for (end, by_peer) in [(end_a, true), (end_b, false)] {
        assert_eq!(
            (end.reason, end.by_peer),
            (StopReason::InjectionLost, by_peer)
        );
    }
    assert_eq!((end_b.released, end_b.kept, end_b.failed), (0, 0, 1));
    a.exits();
    b.exits();

    let before = saboteur.refused();
    let (nurse, _packets) = Agent::start(saboteur.platform());
    nurse.order(Order::Release(vec![Held::Key(A)]));
    until("insistência", || saboteur.refused() >= before + 3);
    assert!(desk.key_down(CODE_A));
    saboteur.sabotage(false);
    let end = nurse.ended();
    assert_eq!((end.released, end.kept, end.failed), (1, 0, 0));
    assert!(!desk.key_down(CODE_A));
    nurse.exits();
}

#[test]
fn rolagem_chega_ao_aplicativo() {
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
    // Perguntar algo pela mesma conexão garante que os pedidos já foram aplicados: o servidor
    // descarta os que ainda estão na fila quando o processo morre.
    assert_eq!(injector.held_locally(A), Some(false));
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
    let spent = (0..10)
        .map(|_| {
            let spent = kill_victim(&server.display, &app.client);
            // O servidor não solta o que o XTEST pressionou. Quem cuida disso é um processo novo,
            // com o diário que o painel guardou.
            assert!(app.client.key_down(CODE_A) && app.client.key_down(CODE_SHIFT));
            assert_eq!(app.client.buttons(), 1);
            let (nurse, _packets) = Agent::start(server.platform());
            let held = vec![Held::Key(A), Held::Key(SHIFT), Held::Button(1)];
            nurse.order(Order::Release(held));
            let end = nurse.ended();
            assert_eq!((end.released, end.kept, end.failed), (3, 0, 0));
            nurse.exits();
            assert!(!app.client.key_down(CODE_A) && !app.client.key_down(CODE_SHIFT));
            assert_eq!(app.client.buttons(), 0);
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
