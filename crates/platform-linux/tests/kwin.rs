//! O adaptador de Wayland contra o KDE Plasma de verdade, em uma máquina sem tela nem dispositivos
//! físicos: o KWin roda virtual, e as mãos da pessoa são outra sessão do portal dele.

#![cfg(target_os = "linux")]

mod apoio;

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::channel;
use std::sync::{PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, Instant};

use apoio::janela::LabWindow;
use apoio::plasma::{HEIGHT, Hands, Plasma, WIDTH};
use apoio::processo::controlling;
use apoio::{A, B, F8, Log, PATIENCE, SHIFT, Seen, recorder, report, until};
use kkvm_ipc::{Event, Order, Rehearsal, Waiting};
use kkvm_platform::{
    Availability, Backend, Cancel, CaptureOptions, DeviceError, Function, KeyUsage, Limitation,
    Phase, Purpose, ScrollUnit, SessionKind, TapState, denormalize,
};
use kkvm_platform_linux::detect::Environment;
use kkvm_wire::{SUBPIXEL, StopReason};

const CONTROL: CaptureOptions = CaptureOptions {
    purpose: Purpose::Control,
    exit_key: F8,
};
const ESCAPE: KeyUsage = KeyUsage::keyboard(0x29);
const QUOTE: KeyUsage = KeyUsage::keyboard(0x34);
const META: KeyUsage = KeyUsage::keyboard(0xE3);

/// Quem mede tem a máquina só para si: outros desktops desenhando ao lado atrasam qualquer um.
static MACHINE: RwLock<()> = RwLock::new(());

fn shared() -> RwLockReadGuard<'static, ()> {
    MACHINE.read().unwrap_or_else(PoisonError::into_inner)
}

fn alone() -> RwLockWriteGuard<'static, ()> {
    MACHINE.write().unwrap_or_else(PoisonError::into_inner)
}

fn begin(hands: &mut Hands, log: &Log) {
    hands.begin(|within| log.next(within) == Some(Seen::State(TapState::Engaged)));
}

/// Digita até o aplicativo daqui receber: ele pode ainda não ter o foco de volta do diálogo.
fn types(hands: &mut Hands, window: &LabWindow) {
    until("teclado no aplicativo daqui", || {
        hands.tap(B);
        window.sees("tecla KeyB desce", Duration::from_millis(20))
    });
}

#[test]
fn portais_de_verdade_sao_reconhecidos() {
    let _machine = shared();
    let Some(mut plasma) = Plasma::start() else {
        return;
    };
    let platform = plasma.platform();
    let diagnosis = platform.diagnosis();
    assert_eq!(diagnosis.session(), SessionKind::Wayland);
    for function in [Function::Control, Function::Receive] {
        let capability = diagnosis.check(function);
        eprintln!("{capability:?}");
        assert_eq!(capability.availability, Availability::Unverified);
        assert!(matches!(
            capability.backend,
            Some(Backend::Portal { version: 1.. })
        ));
    }

    // Sem um aplicativo instalado por trás do processo, o KDE não registra o atalho da parada.
    assert_eq!(platform.local_watch().err(), Some(DeviceError::Unsupported));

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
    let _machine = shared();
    let Some(plasma) = Plasma::start() else {
        return;
    };
    let _others = plasma.hands();
    let window = plasma.window();
    let mut injector = plasma.platform().injector(&Cancel::default()).unwrap();
    assert_eq!(
        injector.limitations(),
        [Limitation::LocalStateUnknown, Limitation::StopByButton]
    );
    let monitors = injector.monitors();
    assert_eq!(monitors.len(), 1);
    assert_eq!(
        (monitors[0].width, monitors[0].height),
        (WIDTH as u32, HEIGHT as u32)
    );

    let (x, y) = denormalize(&monitors[0], 1 << 31, 1 << 31);
    let (x, y) = (x + 40.0, y + 30.0);
    injector.move_to(0, 1 << 31, 1 << 31).unwrap();
    injector.move_by(40 * SUBPIXEL, 30 * SUBPIXEL).unwrap();
    injector.button(3, Phase::Down).unwrap();
    injector.button(3, Phase::Up).unwrap();
    // Arraste.
    injector.button(1, Phase::Down).unwrap();
    injector.move_by(SUBPIXEL * 5 / 2, 0).unwrap();
    injector.button(1, Phase::Up).unwrap();
    injector.scroll(0, 120, ScrollUnit::Notch120).unwrap();
    // Tecla morta: o mapa é do compositor, e quem compõe a letra é o aplicativo.
    for key in [QUOTE, A] {
        injector.key(key, Phase::Down, false).unwrap();
        injector.key(key, Phase::Up, false).unwrap();
    }
    injector.key(SHIFT, Phase::Down, false).unwrap();
    injector.key(A, Phase::Down, false).unwrap();
    // Quem repete é o compositor.
    let seen = window.until("tecla KeyA desce 1");
    let mut left = seen.iter();
    for expected in [
        format!("botao Middle desce {x:.1} {y:.1}"),
        format!("botao Middle sobe {x:.1} {y:.1}"),
        format!("botao Left desce {x:.1} {y:.1}"),
        format!("botao Left sobe {:.1} {y:.1}", x + 2.5),
        "roda linhas 0 1".into(),
        "tecla KeyA desce 0 \"á\"".into(),
        "tecla KeyA desce 0 \"A\"".into(),
    ] {
        assert!(
            left.any(|line| *line == expected),
            "{expected}, nesta ordem, em {seen:?}"
        );
    }
    drop(injector);
    window.until("tecla KeyA sobe");
}

#[test]
fn a_captura_retem_tudo_e_a_saida_devolve() {
    let _machine = shared();
    let Some(plasma) = Plasma::start() else {
        return;
    };
    let mut hands = plasma.hands();
    let window = plasma.window();
    let mut capture = plasma.platform().capture().unwrap();
    let (tap, log) = recorder();
    capture.start(CONTROL, tap).unwrap();
    begin(&mut hands, &log);
    hands.tap(A);
    hands.motion(-30, 5);
    hands.wheel(1);
    hands.click(1);
    let seen = log.until(Seen::Button(1, Phase::Up));
    let expected = [
        Seen::Key(A, Phase::Down, Some(false)),
        Seen::Key(A, Phase::Up, Some(false)),
        Seen::Motion(-30 * SUBPIXEL as i32, 5 * SUBPIXEL as i32),
        Seen::Scroll(0, 120, ScrollUnit::Notch120),
        Seen::Button(1, Phase::Down),
        Seen::Button(1, Phase::Up),
    ];
    assert!(seen.ends_with(&expected), "{seen:?}");
    hands.press(F8);
    log.until(Seen::State(TapState::Disengaged));
    // O que ainda estava pressionado é solto depois do aviso.
    log.until(Seen::Key(F8, Phase::Up, Some(false)));
    hands.release(F8);

    // Cruzar de novo não recomeça nada, e o teclado volta a ser do aplicativo.
    until("uso local de volta", || {
        hands.cross();
        hands.tap(B);
        window.sees("tecla KeyB sobe", Duration::from_millis(20))
    });
    assert!(!window.saw("KeyA"), "o que foi capturado não aparece aqui");
    assert!(log.rest().is_empty());
}

/// Com dois monitores, só a borda de fora serve para começar. A do meio continua sendo passagem.
#[test]
fn a_borda_entre_monitores_nao_captura() {
    let _machine = shared();
    let Some(plasma) = Plasma::with_monitors(2) else {
        return;
    };
    let mut hands = plasma.hands();
    let window = plasma.window();
    let places: Vec<_> = hands
        .0
        .monitors()
        .iter()
        .map(|one| (one.x, one.y))
        .collect();
    assert_eq!(places, [(0, 0), (WIDTH as i32, 0)]);

    let mut capture = plasma.platform().capture().unwrap();
    let (tap, log) = recorder();
    capture.start(CONTROL, tap).unwrap();
    until("barreira ligada", || {
        hands.accept();
        std::thread::sleep(Duration::from_millis(50));
        plasma.armed()
    });
    hands.0.move_to(0, u32::MAX, 1 << 31).unwrap();
    for _ in 0..3 {
        hands.motion(5, 0);
    }
    types(&mut hands, &window);
    assert!(log.rest().is_empty());
    begin(&mut hands, &log);
}

/// O KDE reserva Meta+Shift+Esc para tomar a entrada de volta de qualquer programa.
#[test]
fn o_atalho_do_sistema_encerra() {
    let _machine = shared();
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
    types(&mut hands, &window);
}

#[test]
fn um_computador_controla_o_outro() {
    let _machine = shared();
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
    types(&mut hands, &local);
    assert!(!local.saw("KeyA"), "o que foi capturado não aparece aqui");
}

/// Da tecla de saída até o aplicativo daqui voltar a receber o teclado. O caminho de uma tecla sem
/// captura nenhuma mostra quanto disso é só o KWin, que aqui desenha sem placa de vídeo.
#[test]
fn a_saida_e_rapida() {
    let _machine = alone();
    let Some(plasma) = Plasma::start() else {
        return;
    };
    let mut hands = plasma.hands();
    let window = plasma.window();
    let plain = (0..100).map(|_| {
        let start = Instant::now();
        hands.tap(B);
        window.until("tecla KeyB sobe");
        start.elapsed()
    });
    report(
        "KDE, tecla até o aplicativo daqui, sem captura",
        plain.collect(),
    );

    let mut capture = plasma.platform().capture().unwrap();
    let (mut told, mut whole) = (Vec::new(), Vec::new());
    for _ in 0..20 {
        let (tap, log) = recorder();
        capture.start(CONTROL, tap).unwrap();
        begin(&mut hands, &log);
        window.until("foco 1");
        whole.push(back(&mut hands, &window, |hands| {
            let start = Instant::now();
            hands.press(F8);
            log.until(Seen::State(TapState::Disengaged));
            told.push(start.elapsed());
        }));
        hands.release(F8);
    }
    report("KDE, tecla de saída até a devolução ser pedida", told);
    // Com tão poucas amostras, uma pausa da máquina virtual já estragaria o p99.
    let p50 = report("KDE, tecla de saída até o aplicativo daqui", whole).p50;
    assert!(p50 < Duration::from_millis(50), "{p50:?}");
}

/// Quanto o aplicativo daqui, já com o foco, demora a receber teclas depois de `free`.
fn back(hands: &mut Hands, window: &LabWindow, free: impl FnOnce(&mut Hands)) -> Duration {
    // O que ele já tinha recebido não conta.
    while window.sees("", Duration::ZERO) {}
    let start = Instant::now();
    free(hands);
    while start.elapsed() < PATIENCE {
        hands.tap(B);
        if window.sees("tecla KeyB desce", Duration::from_micros(200)) {
            return start.elapsed();
        }
    }
    panic!("o teclado não voltou para o aplicativo daqui");
}

/// O portal não está no caminho da saída: com o barramento parado, a despedida já devolve tudo.
#[test]
fn a_saida_nao_depende_do_barramento() {
    let _machine = shared();
    let Some(plasma) = Plasma::start() else {
        return;
    };
    let mut hands = plasma.hands();
    let window = plasma.window();
    let mut capture = plasma.platform().capture().unwrap();
    let (tap, log) = recorder();
    capture.start(CONTROL, tap).unwrap();
    begin(&mut hands, &log);
    window.until("foco 1");
    let _frozen = plasma.freeze();
    back(&mut hands, &window, |hands| {
        hands.press(F8);
        log.until(Seen::State(TapState::Disengaged));
    });
}

#[test]
fn queda_do_compositor_encerra_os_dois_lados() {
    let _machine = shared();
    let Some(mut plasma) = Plasma::start() else {
        return;
    };
    let mut hands = plasma.hands();
    let mut capture = plasma.platform().capture().unwrap();
    let (tap, log) = recorder();
    capture.start(CONTROL, tap).unwrap();
    begin(&mut hands, &log);
    plasma.kill("kwin");
    assert_eq!(log.lost(), DeviceError::Lost);
    until("fim da aplicação", || {
        hands.0.key(A, Phase::Down, false).is_err()
    });
}

const VICTIM: &str = "KKVM_TESTE_VITIMA_KDE";
const BUS: &str = "DBUS_SESSION_BUS_ADDRESS";

/// Processo que nunca termina sozinho, preso à entrada de um dos dois jeitos. Só roda quando os
/// testes seguintes o chamam.
#[test]
#[ignore = "auxiliar dos testes de morte do processo"]
fn vitima() {
    let Ok(role) = std::env::var(VICTIM) else {
        return;
    };
    let platform = kkvm_platform_linux::open(Environment {
        session_type: Some("wayland".into()),
        session_bus: std::env::var(BUS).ok(),
        ..Environment::default()
    });
    if role == "aplica" {
        let mut injector = platform.injector(&Cancel::default()).unwrap();
        injector.key(A, Phase::Down, false).unwrap();
        std::thread::sleep(Duration::from_secs(60));
    }
    let mut capture = platform.capture().unwrap();
    let (tap, log) = recorder();
    capture.start(CONTROL, tap).unwrap();
    until("captura", || log.next(Duration::from_secs(1)).is_some());
    let mut out = std::io::stdout();
    writeln!(out, "presa").and_then(|()| out.flush()).unwrap();
    std::thread::sleep(Duration::from_secs(60));
}

fn victim(plasma: &Plasma, role: &str) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "vitima", "--ignored", "--nocapture"])
        .env(VICTIM, role)
        .env(BUS, plasma.environment().session_bus.unwrap())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap()
}

#[test]
fn morte_de_quem_controla_devolve_o_uso_local() {
    let _machine = alone();
    let Some(plasma) = Plasma::start() else {
        return;
    };
    let mut hands = plasma.hands();
    let window = plasma.window();
    let spent = (0..5).map(|_| {
        let mut child = victim(&plasma, "captura");
        let output = BufReader::new(child.stdout.take().unwrap());
        let (sender, held) = channel();
        std::thread::spawn(move || {
            let mut lines = output.lines().map_while(Result::ok);
            lines.any(|line| line.ends_with("presa")) && sender.send(()).is_ok()
        });
        hands.begin(|within| held.recv_timeout(within).is_ok());
        window.until("foco 1");
        let spent = back(&mut hands, &window, |_| child.kill().unwrap());
        child.wait().unwrap();
        spent
    });
    report(
        "KDE, morte de quem controla até o aplicativo daqui",
        spent.collect(),
    );
}

#[test]
fn morte_de_quem_recebe_solta_as_teclas() {
    let _machine = alone();
    let Some(plasma) = Plasma::start() else {
        return;
    };
    let _hands = plasma.hands();
    let window = plasma.window();
    let spent = (0..5).map(|_| {
        let mut child = victim(&plasma, "aplica");
        window.until("tecla KeyA desce");
        let start = Instant::now();
        child.kill().unwrap();
        window.until("tecla KeyA sobe");
        let spent = start.elapsed();
        child.wait().unwrap();
        spent
    });
    report("KDE, morte de quem recebe até a soltura", spent.collect());
}
