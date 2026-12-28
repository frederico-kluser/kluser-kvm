//! Pedidos e fluxo de entrada em um GNOME sem tela. O lançador cria o compositor
//! e o barramento. Uma sessão do próprio portal faz o papel de teclado e mouse.

#![cfg(target_os = "linux")]

mod apoio;

use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use apoio::janela::LabWindow;
use apoio::{A, B, F8, Seen, recorder};
use kkvm_platform::{
    Availability, Backend, Cancel, CaptureOptions, DeviceError, Function, Phase, Purpose,
    SessionKind, TapState,
};
use kkvm_platform_linux::detect::Environment;
use kkvm_wire::SUBPIXEL;

const CONTROL: CaptureOptions = CaptureOptions {
    purpose: Purpose::Control,
    exit_key: F8,
};

fn observed(directory: &Path, marker: &str) {
    let start = Instant::now();
    while !directory.join(marker).exists() {
        assert!(start.elapsed() < Duration::from_secs(6), "faltou {marker}");
        thread::sleep(Duration::from_millis(25));
    }
}

#[test]
#[ignore = "use ci/gnome.sh somente em uma VM descartável"]
fn cancelar_pedir_de_novo_e_devolver_a_entrada() {
    assert_eq!(std::env::var("KKVM_VM_DESCARTAVEL").as_deref(), Ok("1"));
    assert_eq!(std::env::var("WAYLAND_DISPLAY").as_deref(), Ok("kkvm-test"));
    let directory = std::env::var("XDG_RUNTIME_DIR").unwrap();
    let directory = Path::new(&directory);
    let env = Environment::current();
    assert!(env.display.is_none());
    assert_eq!(env.wayland, Some(directory.join("kkvm-test")));
    assert_eq!(env.desktop.as_deref(), Some("GNOME"));
    assert!(directory.join("portal-privado").exists());

    let platform = kkvm_platform_linux::open(env);
    let diagnosis = platform.diagnosis();
    assert_eq!(diagnosis.session(), SessionKind::Wayland);
    for function in [Function::Control, Function::Receive] {
        let capability = diagnosis.check(function);
        assert_eq!(capability.availability, Availability::Unverified);
        assert!(matches!(
            capability.backend,
            Some(Backend::Portal { version: 1.. })
        ));
    }

    let mut capture = platform.capture().unwrap();
    let (tap, log) = recorder();
    capture.start(CONTROL, tap).unwrap();
    observed(directory, "capturar-1");
    assert_eq!(log.next(Duration::from_millis(500)), None);
    capture.stop();
    observed(directory, "cancelar-1");
    assert!(log.rest().is_empty());

    let cancel = Cancel::default();
    let quit = cancel.clone();
    let pending = thread::spawn(move || platform.injector(&quit).err());
    observed(directory, "receber-1");
    thread::sleep(Duration::from_millis(500));
    assert!(!pending.is_finished());
    cancel.cancel();
    assert_eq!(pending.join().unwrap(), Some(DeviceError::Declined));
    observed(directory, "cancelar-2");

    // Agora o seletor virtual aceita o segundo pedido, só para a sessão da VM.
    let platform = kkvm_platform_linux::open(Environment::current());
    let mut injector = platform.injector(&Cancel::default()).unwrap();
    let window = LabWindow::open(&[("WAYLAND_DISPLAY", "kkvm-test")], &["--tela-cheia"]);
    let limit = Duration::from_secs(4);
    assert!(window.sees("foco 1", limit));
    let (tap, log) = recorder();
    capture.start(CONTROL, tap).unwrap();
    observed(directory, "borda-1");
    // Saia do canto. No compositor virtual o movimento apenas horizontal
    // pode correr pela fileira de pixels da extremidade sem cruzar a borda.
    let mut engaged = false;
    thread::sleep(Duration::from_millis(450));
    injector.move_by(-640 * SUBPIXEL, -720 * SUBPIXEL).unwrap();
    thread::sleep(Duration::from_millis(30));
    injector.move_by(0, 360 * SUBPIXEL).unwrap();
    thread::sleep(Duration::from_millis(30));
    for step in 0..80 {
        if step % 25 == 24 {
            injector.move_by(-250 * SUBPIXEL, 0).unwrap();
        }
        injector.move_by(80 * SUBPIXEL, 0).unwrap();
        injector.move_by(5 * SUBPIXEL, 0).unwrap();
        if let Some(event) = log.next(Duration::from_millis(25)) {
            assert_eq!(event, Seen::State(TapState::Engaged));
            engaged = true;
            break;
        }
    }
    assert!(engaged, "a borda virtual não ativou a captura");
    injector.key(B, Phase::Down, false).unwrap();
    injector.key(B, Phase::Up, false).unwrap();
    let captured = log.until(Seen::Key(B, Phase::Up, Some(false)));
    assert!(captured.contains(&Seen::Key(B, Phase::Down, Some(false))));
    injector.key(F8, Phase::Down, false).unwrap();
    log.until(Seen::State(TapState::Disengaged));
    injector.key(F8, Phase::Up, false).unwrap();
    capture.stop();
    thread::sleep(Duration::from_millis(200));
    injector.key(A, Phase::Down, false).unwrap();
    assert!(window.sees("tecla KeyA desce 0", limit));
    drop(injector);
    assert!(window.sees("tecla KeyA sobe", limit));
    assert!(!window.saw("KeyB"));
    assert!(!window.saw("F8 desce"));
}
