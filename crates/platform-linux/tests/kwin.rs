//! O adaptador de Wayland contra o KDE Plasma de verdade, em uma máquina sem tela nem dispositivos
//! físicos: o KWin roda virtual, e as mãos da pessoa são outra sessão do portal dele.

#![cfg(target_os = "linux")]

mod apoio;

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use apoio::plasma::{HEIGHT, Hands, Plasma, WIDTH};
use apoio::processo::controlling;
use apoio::{A, B, F8, Log, SHIFT, Seen, recorder, report, until};
use kkvm_ipc::{Event, Order, Rehearsal, Waiting};
use kkvm_platform::{
    Availability, Backend, Cancel, CaptureOptions, DeviceError, Function, KeyUsage, Phase, Purpose,
    ScrollUnit, SessionKind, TapState,
};
use kkvm_platform_linux::detect::Environment;
use kkvm_wire::StopReason;

const CONTROL: CaptureOptions = CaptureOptions {
    purpose: Purpose::Control,
    exit_key: F8,
};
const ESCAPE: KeyUsage = KeyUsage::keyboard(0x29);
const META: KeyUsage = KeyUsage::keyboard(0xE3);

fn begin(hands: &mut Hands, log: &Log) {
    hands.begin(|within| log.next(within) == Some(Seen::State(TapState::Engaged)));
}

#[test]
fn a_temporario_variantes() {
    panic!("{}", apoio::plasma::variants());
}

#[test]
fn portais_de_verdade_sao_reconhecidos() {
    let Some(mut plasma) = Plasma::start() else {
        return;
    };
    let platform = plasma.platform();
    let diagnosis = platform.diagnosis();
    assert_eq!(diagnosis.session(), SessionKind::Wayland);
    for function in [Function::Control, Function::Receive] {
        let capability = diagnosis.check(function);
        eprintln!("{capability:?}");
        assert_eq!(capability.availability, Availability::NotRequested);
        assert!(matches!(
            capability.backend,
            Some(Backend::Portal { version: 1.. })
        ));
    }

    // Só com o XWayland à vista, a sessão continua sendo Wayland, e ninguém usa o caminho do X11.
    let environment = Environment {
        display: Some(plasma.xwayland()),
        ..Environment::default()
    };
    assert_eq!(environment.session(), SessionKind::Wayland);
    let platform = kkvm_platform_linux::open(environment);
    assert_eq!(platform.capture().err(), Some(DeviceError::Unsupported));
}

#[test]
fn entrada_aplicada_chega_ao_aplicativo() {
    let Some(plasma) = Plasma::start() else {
        return;
    };
    let _others = plasma.hands();
    let window = plasma.window();
    let mut injector = plasma.platform().injector(&Cancel::default()).unwrap();
    eprintln!("{:?}", injector.limitations());
    let monitors = injector.monitors();
    assert_eq!(monitors.len(), 1);
    assert_eq!(
        (monitors[0].width, monitors[0].height),
        (WIDTH as u32, HEIGHT as u32)
    );

    injector.move_to(0, 1 << 31, 1 << 31).unwrap();
    injector.move_by(40 * 256, 30 * 256).unwrap();
    injector.button(3, Phase::Down).unwrap();
    injector.button(3, Phase::Up).unwrap();
    injector.scroll(0, 120, ScrollUnit::Notch120).unwrap();
    injector.key(SHIFT, Phase::Down, false).unwrap();
    injector.key(A, Phase::Down, false).unwrap();
    // Quem repete é o compositor.
    window.until("tecla KeyA desce 1");
    drop(injector);
    window.until("tecla KeyA sobe");
}

#[test]
fn a_captura_retem_tudo_e_a_saida_devolve() {
    let Some(plasma) = Plasma::start() else {
        return;
    };
    let mut hands = plasma.hands();
    let window = plasma.window();
    hands.tap(B);
    window.until("tecla KeyB sobe");

    let mut capture = plasma.platform().capture().unwrap();
    let (tap, log) = recorder();
    capture.start(CONTROL, tap).unwrap();
    begin(&mut hands, &log);
    hands.tap(A);
    hands.motion(-30, 5);
    hands.click(1);
    log.until(Seen::Button(1, Phase::Up));
    hands.press(F8);
    log.until(Seen::State(TapState::Disengaged));
    hands.release(F8);

    // Cruzar de novo não recomeça nada, e o teclado é do aplicativo.
    hands.cross();
    hands.tap(B);
    let seen = window.until("tecla KeyB sobe");
    assert!(!seen.iter().any(|line| line.contains("KeyA")), "{seen:?}");
    assert!(log.rest().is_empty());
    capture.stop();
}

/// O KDE reserva Meta+Shift+Esc para tomar a entrada de volta de qualquer programa.
#[test]
fn o_atalho_do_sistema_encerra() {
    let Some(plasma) = Plasma::start() else {
        return;
    };
    let mut hands = plasma.hands();
    let window = plasma.window();
    let mut capture = plasma.platform().capture().unwrap();
    let (tap, log) = recorder();
    capture.start(CONTROL, tap).unwrap();
    begin(&mut hands, &log);
    for key in [META, SHIFT, ESCAPE] {
        hands.press(key);
    }
    log.until(Seen::State(TapState::Disengaged));
    for key in [ESCAPE, SHIFT, META] {
        hands.release(key);
    }
    hands.tap(B);
    window.until("tecla KeyB sobe");
}

#[test]
fn um_computador_controla_o_outro() {
    let (Some(near), Some(far)) = (Plasma::start(), Plasma::start()) else {
        return;
    };
    let _others = far.hands();
    let window = far.window();
    let mut hands = near.hands();
    let local = near.window();
    let (a, b) = controlling(
        near.platform(),
        far.platform(),
        |a| {
            a.saw(&Event::Rehearsal(Rehearsal::InWindow));
            a.order(Order::Prove);
        },
        |a| {
            a.saw(&Event::Waiting(Waiting::Capture));
            hands.begin(|within| a.sees(&Event::Waiting(Waiting::Peer), within));
        },
    );
    hands.press(SHIFT);
    hands.tap(A);
    hands.release(SHIFT);
    window.until("tecla KeyA desce 0 \"A\"");
    hands.press(B);
    window.until("tecla KeyB desce");
    hands.press(F8);
    window.until("tecla KeyB sobe");
    for end in [a.ended(), b.ended()] {
        assert_eq!(end.reason, StopReason::ControllerExit);
    }
    hands.release(F8);
    hands.release(B);
    a.exits();
    b.exits();
    hands.tap(ESCAPE);
    let seen = local.until("tecla Escape sobe");
    assert!(!seen.iter().any(|line| line.contains("KeyA")), "{seen:?}");
}

const VICTIM: &str = "KKVM_TESTE_VITIMA_KDE";

/// Processo que opera a entrada e nunca termina sozinho. Só roda quando o teste seguinte o chama.
#[test]
#[ignore = "auxiliar do teste de morte do processo"]
fn vitima() {
    let Ok(address) = std::env::var(VICTIM) else {
        return;
    };
    let platform = kkvm_platform_linux::open(Environment {
        session_type: Some("wayland".into()),
        session_bus: Some(address),
        ..Environment::default()
    });
    let mut out = std::io::stdout();
    let mut say = |line: &str| writeln!(out, "{line}").and_then(|()| out.flush()).unwrap();
    let mut injector = platform.injector(&Cancel::default()).unwrap();
    let mut capture = platform.capture().unwrap();
    let (tap, log) = recorder();
    capture.start(CONTROL, tap).unwrap();
    say("esperando");
    until("captura", || log.next(Duration::from_secs(1)).is_some());
    injector.key(A, Phase::Down, false).unwrap();
    injector.flush().unwrap();
    log.until(Seen::Key(A, Phase::Down, Some(false)));
    say("presa");
    std::thread::sleep(Duration::from_secs(60));
}

#[test]
fn morte_do_processo_devolve_o_uso_local() {
    let Some(plasma) = Plasma::start() else {
        return;
    };
    let mut hands = plasma.hands();
    let window = plasma.window();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "vitima", "--ignored", "--nocapture"])
        .env(VICTIM, plasma.environment().session_bus.unwrap())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let output = BufReader::new(child.stdout.take().unwrap());
    let (sender, lines) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in output.lines().map_while(Result::ok) {
            if sender.send(line).is_err() {
                return;
            }
        }
    });
    hands.begin(|within| {
        let deadline = Instant::now() + within;
        let left = || deadline.saturating_duration_since(Instant::now());
        std::iter::from_fn(|| lines.recv_timeout(left()).ok()).any(|line| line.ends_with("presa"))
    });
    let start = Instant::now();
    child.kill().unwrap();
    until("uso local de volta", || {
        hands.tap(B);
        window.sees("tecla KeyB desce", Duration::from_millis(20))
    });
    report(
        "KDE, morte do processo até o uso local",
        vec![start.elapsed()],
    );
    child.wait().unwrap();
}
