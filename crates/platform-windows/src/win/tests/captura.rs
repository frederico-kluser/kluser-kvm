//! Captura: o que é visto, o que é consumido e tudo o que a encerra.

use super::*;

use std::sync::mpsc::RecvTimeoutError;

use kkvm_guard::{ExitCause, Gate, Rehearsal};
use kkvm_platform::{Capture, CaptureOptions, DeviceError, Purpose};
use windows_sys::Win32::System::StationsAndDesktops::{
    CloseDesktop, CreateDesktopW, DESKTOP_CREATEWINDOW, DESKTOP_READOBJECTS, DESKTOP_SWITCHDESKTOP,
    DESKTOP_WRITEOBJECTS, HDESK, OpenInputDesktop, SwitchDesktop,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_NOREPEAT, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_MIDDLEDOWN,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN, RegisterHotKey, UnregisterHotKey,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    PBT_APMPOWERSTATUSCHANGE, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND,
    SendMessageW, WM_POWERBROADCAST, WM_WTSSESSION_CHANGE, WTS_CONSOLE_CONNECT,
    WTS_CONSOLE_DISCONNECT, WTS_REMOTE_DISCONNECT, WTS_SESSION_LOCK, WTS_SESSION_LOGOFF,
    WTS_SESSION_UNLOCK,
};

use crate::win::capture::HookCapture;
use crate::win::pump::{KEYBOARD, LATE, MOUSE};

const NOTHING: [Got; 0] = [];

pub(super) fn start(
    purpose: Purpose,
    exit_key: KeyUsage,
    tap: Arc<dyn Tap>,
) -> Result<HookCapture, DeviceError> {
    let mut capture = HookCapture::default();
    let options = CaptureOptions { purpose, exit_key };
    capture.start(options, tap).map(|()| capture)
}

fn control(tap: &Arc<Recorder>) -> HookCapture {
    let capture = start(Purpose::Control, F8, Arc::clone(tap) as _).expect("captura");
    assert_eq!(tap.take(), [Got::State(TapState::Engaged)]);
    capture
}

/// Guarda com a tecla de saída já ensaiada, no ponto de começar.
fn proven_gate() -> (Arc<Gate>, kkvm_guard::GateReader) {
    let (gate, reader) = Gate::new(F8);
    assert!(gate.rehearse());
    let mut capture = start(Purpose::Rehearsal, F8, Arc::clone(&gate) as _).expect("ensaio");
    strike(SCAN_F8, false);
    assert_eq!(gate.rehearsal(), Rehearsal::Proven);
    capture.stop();
    assert!(gate.finish_rehearsal() && capture.is_neutral());
    (gate, reader)
}

/// Captura com a guarda no comando, na ordem do processo de entrada: o sistema primeiro, ela depois.
fn engaged(gate: &Arc<Gate>) -> HookCapture {
    gate.reset();
    // Cada ensaio vale por uma sessão.
    gate.accept_proof();
    gate.expect_capture();
    let mut capture = start(Purpose::Control, F8, Arc::clone(gate) as _).expect("captura");
    assert!(capture.is_neutral() && gate.engage());
    capture
}

fn lost(reason: DeviceError) -> Got {
    Got::State(TapState::Lost(reason))
}

fn click(flags: u32, data: i32) {
    assert_eq!(sys::send(&[sys::mouse_input(0, 0, data, flags, OTHER)]), 1);
}

#[test]
fn tudo_e_visto_em_ordem_e_nada_chega_aos_aplicativos() {
    let Some(stage) = stage() else { return };
    let tap = Recorder::new(true);
    let mut capture = control(&tap);
    let allocations = tap.allocations();
    let cursor = sys::cursor();

    down(SCAN_A);
    assert!(!sys::is_down(VK_A as u32), "o sistema não a vê pressionada");
    assert!(!capture.is_neutral(), "mas a captura vê");
    down(SCAN_A);
    up(SCAN_A);
    // Enter do bloco numérico, seta e o 4 do bloco numérico, que dividem scan codes.
    for (scan, extended) in [(0x1C, true), (0x4B, true), (0x4B, false)] {
        strike(scan, extended);
    }
    // Um caractere, sem tecla correspondente.
    for flags in [4, 4 | KEYEVENTF_KEYUP] {
        sys::send(&[sys::key_input(0, 0xE7, flags, OTHER)]);
    }
    click(MOUSEEVENTF_LEFTDOWN, 0);
    click(MOUSEEVENTF_LEFTUP, 0);
    click(MOUSEEVENTF_RIGHTDOWN, 0);
    click(MOUSEEVENTF_RIGHTUP, 0);
    click(MOUSEEVENTF_MIDDLEDOWN, 0);
    click(MOUSEEVENTF_MIDDLEUP, 0);
    for button in [1, 2] {
        click(MOUSEEVENTF_XDOWN, button);
        click(MOUSEEVENTF_XUP, button);
    }
    click(MOUSEEVENTF_WHEEL, 30);
    click(MOUSEEVENTF_HWHEEL, -45);

    let (d, u) = (Phase::Down, Phase::Up);
    let mut expected = vec![Got::Key(A, d, Some(false)), Got::Key(A, d, Some(true))];
    expected.push(Got::Key(A, u, Some(false)));
    for usage in [0x58, 0x50, 0x5C] {
        let key = KeyUsage::keyboard(usage);
        expected.extend([Got::Key(key, d, Some(false)), Got::Key(key, u, Some(false))]);
    }
    expected.push(Got::Unmapped);
    for button in 1..=5 {
        expected.extend([Got::Button(button, d), Got::Button(button, u)]);
    }
    expected.extend([Got::Scroll(0, 30), Got::Scroll(-45, 0)]);
    assert_eq!(tap.take(), expected);
    assert_eq!(tap.allocations(), allocations, "nada é alocado por evento");
    assert_eq!(sys::cursor(), cursor);

    assert!(capture.is_neutral());
    capture.stop();
    stage.witness.expect(&[]);
}

#[test]
fn o_que_o_destino_deixa_passar_chega_inteiro() {
    let Some(stage) = stage() else { return };
    let tap = Recorder::new(false);
    let mut capture = control(&tap);
    strike(SCAN_A, false);
    // A tecla de saída também passou pelo gancho: o segundo caminho dela não acusa uma perda.
    strike(SCAN_F8, false);
    capture.pump().stall(Duration::ZERO);
    click(MOUSEEVENTF_XDOWN, 2);
    click(MOUSEEVENTF_XUP, 2);
    click(MOUSEEVENTF_WHEEL, 120);
    assert_eq!(tap.take().len(), 7);
    capture.stop();
    stage.witness.expect(&[
        (WM_KEYDOWN, VK_A),
        (WM_KEYUP, VK_A),
        (WM_KEYUP, VK_F8),
        (WM_XBUTTONDOWN, 2),
        (WM_XBUTTONUP, 2),
        (WM_MOUSEWHEEL, 120),
    ]);
}

#[test]
fn o_que_ja_estava_pressionado_sobe_aqui() {
    let Some(stage) = stage() else { return };
    let tap = Recorder::new(true);
    down(SCAN_A);
    click(MOUSEEVENTF_LEFTDOWN, 0);
    let mut capture = control(&tap);
    assert!(!capture.is_neutral());
    click(MOUSEEVENTF_LEFTUP, 0);
    up(SCAN_A);
    assert!(capture.is_neutral());
    capture.stop();
    stage.witness.expect(&[
        (WM_KEYDOWN, VK_A),
        (WM_LBUTTONDOWN, 0),
        (WM_LBUTTONUP, 0),
        (WM_KEYUP, VK_A),
    ]);
}

#[test]
fn toque_e_caneta_na_tela_sao_uso_local() {
    let Some(stage) = stage() else { return };
    let tap = Recorder::new(true);
    let mut capture = control(&tap);
    // As marcas que o Windows põe no mouse que ele cria a partir de uma caneta e de um toque.
    for mark in [0xFF51_5700, 0xFF51_5780] {
        for flags in [MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP] {
            sys::send(&[sys::mouse_input(0, 0, 0, flags, mark)]);
        }
    }
    assert_eq!(tap.take(), NOTHING);
    capture.stop();
    stage.witness.expect(&[
        (WM_LBUTTONDOWN, 0),
        (WM_LBUTTONUP, 0),
        (WM_LBUTTONDOWN, 0),
        (WM_LBUTTONUP, 0),
    ]);
}

#[test]
fn altgr_trafega_sozinho_e_nao_deixa_ctrl_preso() {
    if !is_disposable() {
        return;
    }
    let Some(stage) = stage() else { return };
    let _layout = Abnt2::on(stage.witness.window as HWND);
    let alt_gr = KeyUsage::keyboard(0xE6);
    let tap = Recorder::new(true);
    let mut capture = control(&tap);
    strike(0x38, true);
    let got = tap.take();
    // O Ctrl inventado só aparece como uma pergunta sem efeito.
    assert_eq!(
        got,
        [
            Got::Motion(0, 0),
            Got::Key(alt_gr, Phase::Down, Some(false)),
            Got::Key(alt_gr, Phase::Up, Some(false)),
        ]
    );
    // Se a captura termina no meio, a cauda também leva o Ctrl.
    assert_eq!(sys::send(&[key(0x38, true, true, OTHER)]), 1);
    capture.release();
    assert_eq!(sys::send(&[key(0x38, true, false, OTHER)]), 1);
    assert_eq!(pressed(), [0u32; 0]);
    capture.stop();
    stage.witness.expect(&[]);
    // Passando, as duas teclas chegam em pares, como sem a captura.
    tap.take();
    tap.swallow.store(false, Ordering::Relaxed);
    let mut capture = control(&tap);
    strike(0x38, true);
    capture.stop();
    assert_eq!(pressed(), [0u32; 0]);
    eventually("Ctrl e Alt, descendo e subindo", || {
        stage.witness.seen.lock().unwrap().len() == 4
    });
}

#[test]
fn shift_com_o_bloco_numerico_nao_prende_o_shift() {
    let Some(stage) = stage() else { return };
    let tap = Recorder::new(true);
    let shift = KeyUsage::keyboard(0xE1);
    let four = KeyUsage::keyboard(0x5C);
    const NUM_LOCK: u16 = 0x45;
    // Com e sem Num Lock, seja qual for o estado inicial. No fim ele volta ao que era.
    for _ in 0..2 {
        strike(NUM_LOCK, false);
        let mut capture = control(&tap);
        down(0x2A);
        strike(0x4B, false);
        capture.release();
        // Com Num Lock, o Windows inventa uma soltura e uma descida de Shift em volta desta tecla.
        strike(0x4B, false);
        up(0x2A);
        let mut got = tap.take();
        got.retain(|got| !matches!(got, Got::Key(_, Phase::Down, Some(true))));
        assert_eq!(
            got,
            [
                Got::Key(shift, Phase::Down, Some(false)),
                Got::Key(four, Phase::Down, Some(false)),
                Got::Key(four, Phase::Up, Some(false)),
                Got::Key(shift, Phase::Up, Some(false)),
            ]
        );
        assert_eq!(pressed(), [0u32; 0], "nada ficou preso");
        capture.stop();
    }
    // Aos aplicativos só chegou a tecla aplicada depois da devolução.
    strike(SCAN_F13, false);
    stage.witness.wait_for((WM_KEYUP, VK_F13));
    let seen = stage.witness.take();
    let known = [0x90, 0x64, 0x25, VK_F13];
    assert!(seen.iter().all(|(_, vk)| known.contains(vk)), "{seen:x?}");
}

#[test]
fn tecla_de_saida_devolve_o_uso_local_no_mesmo_evento() {
    let Some(stage) = stage() else { return };
    let (gate, _reader) = proven_gate();
    let mut delays = Vec::new();
    for _ in 0..20 {
        let mut capture = engaged(&gate);
        // Uma tecla mantida por quem controla, e a saída no meio.
        down(SCAN_A);
        let pressed_at = Instant::now();
        down(SCAN_F8);
        assert_eq!(gate.exit_cause(), Some(ExitCause::ExitKey));
        strike(SCAN_B, false);
        stage.witness.wait_for((WM_KEYUP, VK_B));
        delays.push(pressed_at.elapsed());
        capture.release();
        down(SCAN_A);
        up(SCAN_A);
        up(SCAN_F8);
        assert!(gate.tail_finished() && capture.is_neutral());
        capture.stop();
        stage
            .witness
            .expect(&[(WM_KEYDOWN, VK_B), (WM_KEYUP, VK_B)]);
    }
    report(format_args!(
        "da tecla de saída até outra tecla chegar ao aplicativo: {}",
        percentiles(delays)
    ));
}

#[test]
fn movimento_tem_uma_fonte_so_e_o_tamanho_do_local() {
    let Some(_stage) = stage() else { return };
    // Vai e volta em torno do meio, para nunca encostar na borda.
    let zigzag = |index: u32| match index / 25 % 4 {
        0 => (3, 1),
        1 => (-2, 2),
        2 => (-3, -1),
        _ => (2, -2),
    };
    for per_second in [125, 1_000] {
        let count = per_second * 2;
        let center = (512, 384);
        put_cursor(center.0, center.1);
        let tap = Recorder::new(false);
        let mut capture = control(&tap);
        paced(count, per_second, |i| nudge(zigzag(i).0, zigzag(i).1));
        let end = sys::cursor().unwrap();
        let local = (end.0 - center.0, end.1 - center.1);
        let passing = tap.take();

        put_cursor(center.0, center.1);
        tap.swallow.store(true, Ordering::Relaxed);
        tap.got.lock().unwrap().clear();
        let allocations = tap.allocations();
        let mut costs = Vec::new();
        let mut arrivals = Vec::new();
        paced(count, per_second, |i| {
            let started = Instant::now();
            nudge(zigzag(i).0, zigzag(i).1);
            costs.push(started.elapsed());
            let got = tap.got.lock().unwrap();
            arrivals.push(got.last().unwrap().0.saturating_duration_since(started));
        });
        assert_eq!(sys::cursor(), Some(center), "o ponteiro daqui fica parado");
        // Espera as notícias atrasadas do Raw Input: elas não podem virar movimento.
        sleep(Duration::from_millis(100));
        assert_eq!(tap.allocations(), allocations, "nada é alocado por evento");
        let swallowed = tap.take();
        capture.stop();

        let sum = |got: &[Got]| {
            got.iter().fold((0, 0), |(x, y), got| match got {
                Got::Motion(dx, dy) => (x + dx, y + dy),
                other => panic!("inesperado: {other:?}"),
            })
        };
        assert_eq!(passing.len(), count as usize, "um aviso por evento");
        assert_eq!(swallowed.len(), count as usize, "um aviso por evento");
        assert_eq!(sum(&passing), (local.0 * 256, local.1 * 256));
        let remote = sum(&swallowed);
        let error = (remote.0 / 256 - local.0).abs() + (remote.1 / 256 - local.1).abs();
        // Parado, o ponteiro arredonda cada passo de um jeito um pouco diferente.
        assert!(
            error <= 5 + count as i32 / 100,
            "local {local:?}, enviado {remote:?}"
        );
        report(format_args!(
            "movimento a {per_second} Hz: {count} aplicados, {} vistos, diferença do local {error} \
             px; até o destino {}; volta do SendInput {}",
            swallowed.len(),
            percentiles(arrivals),
            percentiles(costs),
        ));
    }
}

#[test]
fn deslocamento_passa_da_borda() {
    let Some(_stage) = stage() else { return };
    let tap = Recorder::new(true);
    put_cursor(0, 0);
    let mut capture = control(&tap);
    for _ in 0..10 {
        nudge(-40, -40);
    }
    capture.stop();
    let got = tap.take();
    assert_eq!(got.len(), 10);
    for got in got {
        assert!(
            matches!(got, Got::Motion(x, y) if x < -256 && y < -256),
            "{got:?}"
        );
    }
}

#[test]
fn dispositivo_absoluto_vira_deslocamento_entre_pontos() {
    let Some(_stage) = stage() else { return };
    let tap = Recorder::new(true);
    let mut capture = control(&tap);
    let (x, y) = sys::cursor().unwrap();
    // Até o Raw Input dizer que tipo é, o ponto é medido a partir do ponteiro. Depois, repetir o mesmo
    // ponto não é movimento.
    eventually("tipo do dispositivo", || {
        sys::send(&[sys::move_to_pixel(x + 20, y, OTHER)]);
        tap.take() == [Got::Motion(0, 0)]
    });
    for (dx, dy) in [(30, 0), (30, 15), (0, 0)] {
        sys::send(&[sys::move_to_pixel(x + dx, y + dy, OTHER)]);
    }
    capture.stop();
    let pixels = |x, y| Got::Motion(x * 256, y * 256);
    assert_eq!(tap.take(), [pixels(10, 0), pixels(0, 15), pixels(-30, -15)]);
}

#[test]
fn entrada_do_proprio_programa_nao_e_da_pessoa() {
    let Some(stage) = stage() else { return };
    let (gate, _reader) = Gate::new(F8);
    assert!(gate.rehearse());
    let mut capture = start(Purpose::Rehearsal, F8, Arc::clone(&gate) as _).expect("ensaio");
    for phase in [true, false] {
        sys::send(&[key(SCAN_F8, false, phase, sys::OWN)]);
    }
    assert_eq!(gate.rehearsal(), Rehearsal::Waiting, "não prova a saída");
    capture.stop();
    stage.witness.expect(&[(WM_KEYUP, VK_F8)]);

    let tap = Recorder::new(true);
    let mut capture = control(&tap);
    for phase in [true, false] {
        sys::send(&[key(SCAN_A, false, phase, sys::OWN)]);
    }
    sys::send(&[sys::mouse_input(4, 0, 0, MOUSEEVENTF_MOVE, sys::OWN)]);
    assert_eq!(tap.take(), NOTHING);
    capture.stop();
    stage
        .witness
        .expect(&[(WM_KEYDOWN, VK_A), (WM_KEYUP, VK_A)]);
}

#[test]
fn destino_lento_encerra_e_nao_prende_tecla() {
    let Some(stage) = stage() else { return };
    let tap = Recorder::new(true);
    let mut capture = control(&tap);
    // Mais que os 300 ms que o Windows espera: ele entrega a descida por conta própria.
    tap.nap.store(450, Ordering::Relaxed);
    down(SCAN_A);
    eventually("perda percebida", || tap.has(lost(DeviceError::Lost)));
    stage.witness.wait_for((WM_KEYDOWN, VK_A));
    up(SCAN_A);
    assert_eq!(pressed(), [0u32; 0], "a subida também chegou");
    // Nada retoma sozinho.
    strike(SCAN_B, false);
    nudge(3, 3);
    assert_eq!(
        tap.take(),
        [
            Got::Key(A, Phase::Down, Some(false)),
            lost(DeviceError::Lost),
            Got::Key(A, Phase::Up, Some(false)),
        ],
        "e a subida acaba também com a cauda do destino"
    );
    capture.stop();
    stage.witness.expect(&[
        (WM_KEYDOWN, VK_A),
        (WM_KEYUP, VK_A),
        (WM_KEYDOWN, VK_B),
        (WM_KEYUP, VK_B),
    ]);
}

#[test]
fn thread_presa_encerra_e_nao_prende_tecla() {
    let Some(stage) = stage() else { return };
    let tap = Recorder::new(true);
    let mut capture = control(&tap);
    capture.pump().stall(Duration::from_millis(700));
    down(SCAN_A);
    let waited = Instant::now();
    eventually("perda percebida", || tap.has(lost(DeviceError::Lost)));
    report(format_args!(
        "thread presa por 700 ms: perda percebida {} ms depois de a tecla descer; o gancho {} a tecla",
        waited.elapsed().as_millis(),
        if tap.has(Got::Key(A, Phase::Down, Some(false))) {
            "ainda recebeu"
        } else {
            "não recebeu"
        }
    ));
    up(SCAN_A);
    assert_eq!(pressed(), [0u32; 0], "nada ficou preso");
    capture.stop();
    strike(SCAN_B, false);
    stage.witness.expect(&[
        (WM_KEYDOWN, VK_A),
        (WM_KEYUP, VK_A),
        (WM_KEYDOWN, VK_B),
        (WM_KEYUP, VK_B),
    ]);
}

#[test]
fn comeco_atrasado_desiste_sem_deixar_nada() {
    let Some(stage) = stage() else { return };
    let tap = Recorder::new(true);
    // A thread só começa a trabalhar depois que quem pediu deixou de esperar.
    LATE.store(3_000, Ordering::Relaxed);
    let refused = start(Purpose::Control, F8, Arc::clone(&tap) as _).err();
    assert_eq!(refused, Some(DeviceError::Lost));
    let story = [Got::State(TapState::Engaged), lost(DeviceError::Lost)];
    assert_eq!(tap.take(), story);
    strike(SCAN_A, false);
    stage
        .witness
        .expect(&[(WM_KEYDOWN, VK_A), (WM_KEYUP, VK_A)]);
    assert_eq!(tap.take(), NOTHING);
    // E o lugar ficou livre para outra.
    drop(control(&tap));
}

#[test]
fn gancho_removido_em_silencio_e_percebido() {
    let Some(_stage) = stage() else { return };
    // Teclado perdido enquanto só o mouse se mexe, e mouse perdido.
    for which in [KEYBOARD, MOUSE] {
        let tap = Recorder::new(true);
        let mut capture = control(&tap);
        nudge(2, 0);
        sleep(Duration::from_millis(700));
        // Parado, nada é aplicado: o bloqueio automático de tela continua contando.
        let idle = sys::last_input();
        sleep(Duration::from_millis(700));
        assert_eq!(sys::last_input(), idle, "sem conferência à toa");
        capture.pump().sabotage(which);
        let started = Instant::now();
        eventually("perda percebida", || {
            nudge(1, 0);
            nudge(-1, 0);
            sleep(Duration::from_millis(5));
            tap.has(lost(DeviceError::Lost))
        });
        report(format_args!(
            "gancho {which} removido em silêncio, percebido em {} ms",
            started.elapsed().as_millis()
        ));
        capture.stop();
    }
}

#[test]
fn tecla_de_saida_funciona_sem_o_gancho() {
    let Some(stage) = stage() else { return };
    let (gate, _reader) = proven_gate();
    let mut by_key = 0;
    // Sozinha, e com Shift, Ctrl, Alt e Ctrl+Alt.
    for held in [&[][..], &[0x2A], &[0x1D], &[0x38], &[0x1D, 0x38]] {
        let mut capture = engaged(&gate);
        capture.pump().sabotage(KEYBOARD);
        held.iter().copied().for_each(down);
        down(SCAN_F8);
        eventually("saída sem o gancho", || gate.exit_cause().is_some());
        // Se a conferência periódica cair no mesmo instante, ela encerra primeiro. Também serve.
        by_key += u32::from(gate.exit_cause() == Some(ExitCause::ExitKey));
        up(SCAN_F8);
        held.iter().copied().for_each(up);
        capture.stop();
        assert!(gate.tail_finished());
    }
    assert!(by_key >= 4, "pela tecla: {by_key} de 5");
    if by_key == 5 {
        let seen = stage.witness.take();
        let is_exit = |(message, vk): &(u32, usize)| {
            *vk == VK_F8 && matches!(*message, WM_KEYDOWN | WM_SYSKEYDOWN)
        };
        assert!(!seen.iter().any(is_exit), "{seen:x?}");
    }
}

#[test]
fn ensaio_so_vale_pelo_gancho_e_nao_prende_o_mouse() {
    let Some(_stage) = stage() else { return };
    let tap = Recorder::new(true);
    let mut capture = start(Purpose::Rehearsal, F8, Arc::clone(&tap) as _).expect("ensaio");
    let before = sys::cursor().unwrap();
    nudge(20, 0);
    assert!(sys::cursor().unwrap().0 > before.0);
    assert_eq!(tap.take(), [Got::State(TapState::Engaged)]);
    // O segundo caminho acusa que o gancho não viu a tecla, mas não prova que ela funciona.
    capture.pump().sabotage(KEYBOARD);
    strike(SCAN_F8, false);
    eventually("perda percebida", || tap.has(lost(DeviceError::Lost)));
    capture.stop();
    assert_eq!(tap.take(), [lost(DeviceError::Lost)]);
}

#[test]
fn tecla_de_saida_sem_segundo_caminho_e_recusada() {
    let Some(_stage) = stage() else { return };
    let tap = Recorder::new(true);
    let refuse = |usage| {
        let key = KeyUsage::keyboard(usage);
        start(Purpose::Rehearsal, key, Arc::clone(&tap) as _).err()
    };
    assert_eq!(refuse(0x45), Some(DeviceError::Busy), "F12 é do depurador");
    assert_eq!(refuse(0xE4), Some(DeviceError::Unsupported), "modificador");
    assert_eq!(refuse(0x5F), Some(DeviceError::Unsupported), "7 numérico");
    // SAFETY: registra e devolve a tecla nesta mesma thread.
    unsafe { assert_ne!(RegisterHotKey(null_mut(), 7, MOD_NOREPEAT, VK_F8 as u32), 0) };
    assert_eq!(refuse(0x41), Some(DeviceError::Busy), "de outro programa");
    // SAFETY: idem.
    unsafe { UnregisterHotKey(null_mut(), 7) };
    assert_eq!(tap.take(), NOTHING, "nenhuma chegou a começar");

    let mut capture = control(&tap);
    assert_eq!(refuse(0x47), Some(DeviceError::Busy), "uma captura por vez");
    capture.stop();
    drop(control(&tap));
}

#[test]
fn devolver_vence_o_destino_e_a_tecla_de_saida_volta_a_ser_comum() {
    let Some(stage) = stage() else { return };
    let tap = Recorder::new(true);
    let mut capture = control(&tap);
    let before = sys::cursor().unwrap();
    capture.release();
    strike(SCAN_A, false);
    nudge(20, 0);
    eventually("tecla de saída livre", || {
        strike(SCAN_F8, false);
        let seen = stage.witness.seen.lock().unwrap();
        seen.contains(&(WM_KEYDOWN, VK_F8))
    });
    assert!(sys::cursor().unwrap().0 > before.0);
    assert_eq!(tap.take(), NOTHING, "o destino não vê o uso local");
    capture.release();
    capture.stop();
    capture.stop();
}

#[test]
fn parar_espera_a_soltura_com_limite() {
    let Some(stage) = stage() else { return };
    let tap = Recorder::new(true);
    for released in [true, false] {
        let mut capture = control(&tap);
        down(SCAN_A);
        let (done, stopped) = channel();
        let stopping = spawn(move || {
            let started = Instant::now();
            capture.stop();
            done.send(started.elapsed()).unwrap();
        });
        let early = stopped.recv_timeout(Duration::from_millis(300));
        assert_eq!(early, Err(RecvTimeoutError::Timeout), "tecla mantida");
        down(SCAN_A);
        if released {
            up(SCAN_A);
        }
        let took = stopped
            .recv_timeout(Duration::from_secs(5))
            .expect("limite");
        // O relógio do sistema anda de 16 em 16 ms.
        assert_eq!(took < Duration::from_millis(1_900), released, "{took:?}");
        stopping.join().unwrap();
        tap.take();
        stage.witness.expect(&[]);
    }
}

/// Outra área de trabalho recebendo a entrada, como na tela de bloqueio. A original volta no fim.
pub(super) struct Elsewhere {
    here: HDESK,
    other: HDESK,
}

impl Elsewhere {
    pub(super) fn switch() -> Self {
        let access = DESKTOP_CREATEWINDOW
            | DESKTOP_READOBJECTS
            | DESKTOP_WRITEOBJECTS
            | DESKTOP_SWITCHDESKTOP;
        // SAFETY: nome estático, e as duas áreas são fechadas em `drop`.
        let desktops = unsafe {
            Self {
                here: OpenInputDesktop(0, 0, access),
                other: CreateDesktopW(
                    windows_sys::w!("kkvm-ensaio"),
                    null(),
                    null(),
                    0,
                    access,
                    null(),
                ),
            }
        };
        // SAFETY: a área acabou de ser criada.
        assert_ne!(unsafe { SwitchDesktop(desktops.other) }, 0);
        desktops
    }
}

impl Drop for Elsewhere {
    fn drop(&mut self) {
        // SAFETY: as duas foram abertas em `switch` e são usadas pela última vez.
        unsafe {
            SwitchDesktop(self.here);
            CloseDesktop(self.other);
            CloseDesktop(self.here);
        }
        eventually("área de volta", sys::receives_input);
    }
}

#[test]
fn outra_area_de_trabalho_encerra() {
    if !is_disposable() {
        return;
    }
    let Some(_stage) = stage() else { return };
    let tap = Recorder::new(true);
    let mut capture = control(&tap);
    down(SCAN_A);
    let started = Instant::now();
    let elsewhere = Elsewhere::switch();
    eventually("troca percebida", || {
        tap.has(lost(DeviceError::SessionChanged))
    });
    report(format_args!(
        "troca de área de trabalho percebida em {} ms",
        started.elapsed().as_millis()
    ));
    assert!(!capture.is_neutral(), "não dá para saber daqui");
    let started = Instant::now();
    capture.stop();
    assert!(
        started.elapsed() < Duration::from_millis(1_900),
        "sem cauda"
    );
    let refused = start(Purpose::Control, F8, Recorder::new(true)).err();
    assert_eq!(refused, Some(DeviceError::SessionChanged));
    drop(elsewhere);
    assert_eq!(
        tap.take(),
        [
            Got::Key(A, Phase::Down, Some(false)),
            lost(DeviceError::SessionChanged)
        ]
    );
    up(SCAN_A);
    assert_eq!(pressed(), [0u32; 0]);
}

#[test]
fn bloqueio_troca_de_usuario_e_suspensao_encerram() {
    let Some(_stage) = stage() else { return };
    let tap = Recorder::new(true);
    // Os avisos são os do Windows, mas aqui quem os manda é o ensaio.
    let notify = |capture: &HookCapture, message, event: u32| {
        // SAFETY: a janela é deste processo, e a mensagem não leva ponteiros.
        unsafe { SendMessageW(capture.pump().window(), message, event as usize, 0) };
    };
    let mut capture = control(&tap);
    // Desbloquear, voltar ao console ou mudar de bateria para tomada não encerra nada.
    notify(&capture, WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK);
    notify(&capture, WM_WTSSESSION_CHANGE, WTS_CONSOLE_CONNECT);
    notify(&capture, WM_POWERBROADCAST, PBT_APMPOWERSTATUSCHANGE);
    assert_eq!(tap.take(), NOTHING);
    capture.stop();
    for (message, event) in [
        (WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK),
        (WM_WTSSESSION_CHANGE, WTS_SESSION_LOGOFF),
        (WM_WTSSESSION_CHANGE, WTS_CONSOLE_DISCONNECT),
        (WM_WTSSESSION_CHANGE, WTS_REMOTE_DISCONNECT),
        (WM_POWERBROADCAST, PBT_APMSUSPEND),
        (WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC),
        (WM_POWERBROADCAST, PBT_APMRESUMESUSPEND),
    ] {
        let mut capture = control(&tap);
        notify(&capture, message, event);
        let told = tap.take();
        assert_eq!(told, [lost(DeviceError::SessionChanged)], "aviso {event}");
        capture.stop();
    }
}

#[test]
fn atalhos_do_sistema_nao_agem_aqui() {
    let Some(stage) = stage() else { return };
    let tap = Recorder::new(true);
    let mut capture = control(&tap);
    // Menu Iniciar, Alt+Tab, Ctrl+Esc, Win+D e volume.
    for keys in [
        &[(0x5B, true)][..],
        &[(0x38, false), (0x0F, false)],
        &[(0x1D, false), (0x01, false)],
        &[(0x5B, true), (0x20, false)],
        &[(0x30, true)],
    ] {
        for (scan, extended) in keys {
            sys::send(&[key(*scan, *extended, true, OTHER)]);
        }
        for (scan, extended) in keys.iter().rev() {
            sys::send(&[key(*scan, *extended, false, OTHER)]);
        }
        sleep(Duration::from_millis(150));
        assert_eq!(
            sys::foreground() as isize,
            stage.witness.window,
            "{keys:x?}"
        );
    }
    assert_eq!(tap.take().len(), 16);
    capture.stop();
    stage.witness.expect(&[]);
}
