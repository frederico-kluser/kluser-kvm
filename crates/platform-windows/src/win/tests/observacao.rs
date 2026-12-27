//! Quem recebe: o teclado físico separado do que os programas aplicam, e o diagnóstico.

use super::*;

use std::sync::atomic::AtomicU32;

use kkvm_platform::{
    Availability, Backend, DeviceError, Diagnosis, Function, Injector, Limitation, LocalSink,
    LocalWatch, Missing, SessionKind,
};

use super::aplicacao::injector;
use super::captura::Elsewhere;
use crate::win::diagnosis::WindowsDiagnosis;
use crate::win::observer::{KeyboardWatch, Observer};

/// Destino que anota as teclas físicas.
#[derive(Default)]
pub(super) struct Desk {
    seen: Mutex<Vec<(KeyUsage, Phase)>>,
    swallow: AtomicBool,
    changed: AtomicU32,
}

impl Desk {
    fn take(&self) -> Vec<(KeyUsage, Phase)> {
        std::mem::take(&mut *self.seen.lock().unwrap())
    }

    pub(super) fn changes(&self) -> u32 {
        self.changed.load(Ordering::Relaxed)
    }
}

impl LocalSink for Desk {
    fn key(&self, key: KeyUsage, phase: Phase) -> Verdict {
        self.seen.lock().unwrap().push((key, phase));
        if self.swallow.load(Ordering::Relaxed) {
            Verdict::Swallow
        } else {
            Verdict::Pass
        }
    }

    fn stop(&self) {
        unreachable!("o Windows sempre diz a tecla");
    }

    fn session_changed(&self) {
        self.changed.fetch_add(1, Ordering::Relaxed);
    }
}

pub(super) fn watch() -> (KeyboardWatch, Arc<Desk>) {
    let desk = Arc::new(Desk::default());
    let mut watch = KeyboardWatch::default();
    watch.start(Arc::clone(&desk) as _).expect("observação");
    (watch, desk)
}

fn finger(scan: u16, down: bool) {
    assert_eq!(sys::send(&[key(scan, false, down, FINGER)]), 1);
}

#[test]
fn so_o_dedo_conta_e_uma_vez_por_transicao() {
    let Some(stage) = stage() else { return };
    let mut injector = injector();
    let (mut watch, desk) = watch();
    // Aplicada por aqui e por outro programa.
    injector.key(A, Phase::Down, false).unwrap();
    assert_eq!(injector.held_locally(A), Some(false));
    injector.key(A, Phase::Up, false).unwrap();
    strike(SCAN_A, false);
    assert_eq!(desk.take().len(), 0);
    // O dedo, com repetição, enquanto o programa também a segura.
    injector.key(A, Phase::Down, false).unwrap();
    for _ in 0..3 {
        finger(SCAN_A, true);
    }
    assert_eq!(injector.held_locally(A), Some(true));
    injector.key(A, Phase::Up, false).unwrap();
    assert_eq!(injector.held_locally(A), Some(true), "o dedo continua lá");
    finger(SCAN_A, false);
    assert_eq!(injector.held_locally(A), Some(false));
    assert_eq!(desk.take(), [(A, Phase::Down), (A, Phase::Up)]);
    // Depois de parar, ninguém mais é avisado, e quem aplica continua sabendo.
    watch.stop();
    watch.stop();
    finger(SCAN_A, true);
    assert_eq!(injector.held_locally(A), Some(true));
    finger(SCAN_A, false);
    assert_eq!(desk.take().len(), 0);
    assert_eq!(pressed(), [0u32; 0]);
    assert!(!stage.witness.take().is_empty(), "nada foi escondido");
}

#[test]
fn bloco_numerico_aplicado_com_shift_nao_parece_um_dedo() {
    let Some(_stage) = stage() else { return };
    let mut injector = injector();
    let (_watch, desk) = watch();
    let [num_lock, shift, four] = [0x53, 0xE1, 0x5C].map(KeyUsage::keyboard);
    // Com e sem Num Lock, seja qual for o estado inicial. No fim ele volta ao que era.
    for _ in 0..2 {
        injector.key(num_lock, Phase::Down, false).unwrap();
        injector.key(num_lock, Phase::Up, false).unwrap();
        injector.key(shift, Phase::Down, false).unwrap();
        // Com Num Lock, o Windows entrega a soltura desta sem dizer que veio de um programa.
        injector.key(four, Phase::Down, false).unwrap();
        injector.key(four, Phase::Up, false).unwrap();
        injector.key(shift, Phase::Up, false).unwrap();
    }
    assert_eq!(desk.take().len(), 0);
    for key in [shift, four] {
        assert_eq!(injector.held_locally(key), Some(false));
    }
    assert_eq!(pressed(), [0u32; 0]);
}

#[test]
fn tecla_consumida_nao_chega_ao_aplicativo() {
    let Some(stage) = stage() else { return };
    let (mut watch, desk) = watch();
    desk.swallow.store(true, Ordering::Relaxed);
    finger(SCAN_F8, true);
    finger(SCAN_F8, true);
    finger(SCAN_F8, false);
    stage.witness.expect(&[]);
    // Parar com a tecla ainda embaixo: a soltura continua escondida, para não sobrar metade.
    finger(SCAN_F8, true);
    watch.stop();
    finger(SCAN_F8, true);
    finger(SCAN_F8, false);
    finger(SCAN_A, true);
    finger(SCAN_A, false);
    stage
        .witness
        .expect(&[(WM_KEYDOWN, VK_A), (WM_KEYUP, VK_A)]);
}

#[test]
fn tecla_segurada_antes_de_comecar_e_uma_incognita() {
    let Some(_stage) = stage() else { return };
    down(SCAN_A);
    let mut injector = injector();
    assert_eq!(injector.held_locally(A), None, "dedo ou programa?");
    assert_eq!(injector.held_locally(F8), Some(false));
    up(SCAN_A);
}

#[test]
fn uma_observacao_por_vez_com_um_gancho_so() {
    let Some(_stage) = stage() else { return };
    let (mut first, _) = watch();
    let desk = Arc::new(Desk::default());
    let mut second = KeyboardWatch::default();
    let start = second.start(Arc::clone(&desk) as _);
    assert_eq!(start, Err(DeviceError::Busy));
    let one = Observer::shared().unwrap();
    let two = Observer::shared().unwrap();
    assert!(Arc::ptr_eq(&one, &two));
    first.stop();
    assert_eq!(second.start(desk), Ok(()));
}

#[test]
fn sem_o_gancho_a_sessao_termina() {
    let Some(_stage) = stage() else { return };
    let mut injector = injector();
    let (_watch, desk) = watch();
    let observer = Observer::shared().unwrap();
    observer.sabotage();
    // Basta quem controla continuar usando o mouse para a falta aparecer.
    eventually("perda percebida", || {
        injector.move_by(256, 0).unwrap();
        sleep(Duration::from_millis(5));
        injector.move_by(-256, 0).unwrap();
        desk.changes() == 1
    });
    assert_eq!(injector.held_locally(A), None, "não afirma o que não sabe");
    let fresh = Observer::shared().unwrap();
    assert!(
        !Arc::ptr_eq(&observer, &fresh),
        "um novo pedido não usa o morto"
    );
}

#[test]
fn outra_area_de_trabalho_encerra_quem_recebe() {
    if !is_disposable() {
        return;
    }
    let Some(_stage) = stage() else { return };
    let mut injector = injector();
    let (_watch, desk) = watch();
    let diagnosis = WindowsDiagnosis;
    assert!(diagnosis.check(Function::Receive).availability.is_ready());
    let elsewhere = Elsewhere::switch();
    eventually("troca percebida", || desk.changes() == 1);
    assert!(injector.key(A, Phase::Down, false).is_err());
    assert!(injector.move_by(2_560, 0).is_err());
    let locked = Availability::Unavailable(Missing::GraphicalSession);
    for function in [Function::Control, Function::Receive, Function::ShareScreen] {
        let capability = diagnosis.check(function);
        assert_eq!(capability.availability, locked);
        assert!(capability.help.is_some() && capability.backend.is_none());
    }
    let discovery = diagnosis.check(Function::Discover);
    assert_eq!(discovery.availability, Availability::Unverified);
    assert!(discovery.help.is_some(), "o firewall não é consultado");
    drop(elsewhere);
    assert!(diagnosis.check(Function::Receive).availability.is_ready());
    assert_eq!(pressed(), [0u32; 0]);
}

#[test]
fn diagnostico_nao_tem_efeito_colateral() {
    let Some(_stage) = stage() else { return };
    let diagnosis = WindowsDiagnosis;
    let (input, front) = (sys::last_input(), sys::foreground());
    assert_eq!(diagnosis.session(), SessionKind::WindowsDesktop);
    for function in Function::ALL {
        let capability = diagnosis.check(function);
        assert_eq!(
            diagnosis.request(function),
            capability,
            "não há o que pedir"
        );
        assert_eq!(capability.function, function);
        report(format_args!(
            "{function:?}: {:?}, compilação {}",
            capability.availability,
            sys::build()
        ));
    }
    let control = diagnosis.check(Function::Control);
    assert_eq!(control.backend, Some(Backend::Win32));
    assert!(control.limitations.contains(&Limitation::SecureSequences));
    let privileged = control.limitations.contains(&Limitation::HigherPrivilege);
    assert_eq!(privileged, !sys::is_elevated());
    assert_eq!((sys::last_input(), sys::foreground()), (input, front));
}
