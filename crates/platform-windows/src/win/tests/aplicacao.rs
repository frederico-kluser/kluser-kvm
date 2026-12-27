//! Aplicação de entrada: o que os aplicativos recebem de verdade, e a limpeza.

use super::*;

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::AtomicUsize;
use std::sync::mpsc::{Receiver as Lines, Sender};

use kkvm_input_map::{ALL, button};
use kkvm_platform::{Cancel, DeviceError, InjectError, Injector, RepeatOwner, SessionKind};
use kkvm_receiver::{Limits, Receiver, Released, Status};
use kkvm_wire::{Anchor, Body, Lane, Packet, PointerMode, StopReason};
use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, HWND_TOPMOST, SWP_NOSIZE, SetWindowPos,
};

use crate::keys::Seen;
use crate::win::injector::{SendInputInjector, button_event};
use crate::win::observer::Observer;
use crate::win::pump::{Handler, KeyEvent, Options, Pump};

const SHIFT: KeyUsage = KeyUsage::keyboard(0xE1);
const B: KeyUsage = KeyUsage::keyboard(0x05);
const C: KeyUsage = KeyUsage::keyboard(0x06);

pub(super) fn injector() -> SendInputInjector {
    SendInputInjector::new(Observer::shared().expect("observador"))
}

/// Desce e sobe cada tecla.
fn tap(injector: &mut dyn Injector, keys: &[KeyUsage]) {
    for key in keys {
        injector.key(*key, Phase::Down, false).unwrap();
        injector.key(*key, Phase::Up, false).unwrap();
    }
}

/// A janela de ensaio do projeto, em outro processo.
struct Lab {
    process: Child,
    lines: Lines<String>,
    window: HWND,
}

impl Lab {
    fn open() -> Self {
        let built = Command::new(env!("CARGO"))
            .args(["build", "-p", "kkvm-lab-window", "--locked"])
            .output()
            .expect("cargo");
        assert!(built.status.success(), "janela de ensaio compilada");
        let mut path = std::env::current_exe().unwrap();
        path.pop();
        path.set_file_name("kkvm-lab-window.exe");
        let mut process = Command::new(path)
            .args(["--segundos", "60"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("janela de ensaio aberta");
        let output = BufReader::new(process.stdout.take().unwrap());
        let (say, lines) = channel();
        spawn(move || {
            for line in output.lines().map_while(Result::ok) {
                if say.send(line).is_err() {
                    break;
                }
            }
        });
        let mut window = null_mut();
        eventually("janela de ensaio", || {
            // SAFETY: título estático.
            window =
                unsafe { FindWindowW(null(), windows_sys::w!("Kluser KVM · janela de ensaio")) };
            !window.is_null()
        });
        // Por cima da testemunha, que também fica sempre na frente.
        // SAFETY: só muda o lugar de uma janela comum.
        unsafe { SetWindowPos(window, HWND_TOPMOST, 40, 40, 0, 0, SWP_NOSIZE) };
        bring_to_front(window);
        let lab = Self {
            process,
            lines,
            window,
        };
        lab.until("foco 1");
        let (left, top) = lab.corner();
        // Por um instante o mouse ainda pode valer para a janela que estava ali.
        eventually("mouse na janela de ensaio", || {
            nudge(1, 0);
            put_cursor(left + 320, top + 200);
            lab.everything().iter().any(|line| is_pointer(line))
        });
        lab.lines();
        lab
    }

    /// O que ela relatou até uma linha que comece assim.
    #[track_caller]
    fn until(&self, end: &str) -> Vec<String> {
        let mut seen = Vec::new();
        loop {
            match self.lines.recv_timeout(Duration::from_secs(10)) {
                Ok(line) if line.starts_with(end) => return seen,
                Ok(line) => seen.push(line),
                Err(_) => panic!("faltou “{end}” depois de {seen:?}"),
            }
        }
    }

    /// Canto superior esquerdo da área útil.
    fn corner(&self) -> (i32, i32) {
        let mut at = POINT::default();
        // SAFETY: `at` é válida para escrita.
        unsafe { ClientToScreen(self.window, &mut at) };
        (at.x, at.y)
    }

    /// Tudo o que ela relatou desde a última consulta. Uma tecla digitada agora marca o fim.
    #[track_caller]
    fn everything(&self) -> Vec<String> {
        strike(SCAN_F13, false);
        let mut seen = self.until("tecla F13 sobe");
        seen.retain(|line| !line.starts_with("tecla F13"));
        seen
    }

    /// O mesmo, sem o ponteiro: quando as janelas mudam, o Windows repete a posição dele mesmo parado.
    #[track_caller]
    fn lines(&self) -> Vec<String> {
        let mut seen = self.everything();
        seen.retain(|line| !is_pointer(line));
        seen
    }

    /// O texto que as teclas produziram.
    #[track_caller]
    fn text(&self) -> String {
        let quoted = |line: &String| {
            let text = line.strip_prefix("tecla ")?.split_once('"')?.1;
            Some(text.strip_suffix('"')?.to_owned())
        };
        self.lines().iter().filter_map(quoted).collect()
    }
}

fn is_pointer(line: &str) -> bool {
    line.starts_with("ponteiro")
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

#[test]
fn janela_de_ensaio_recebe_teclado_mouse_e_roda() {
    let Some(_stage) = stage() else { return };
    let lab = Lab::open();
    let mut injector = injector();
    let kb = KeyUsage::keyboard;

    // Letra com repetição, os dois Enter, e o Shift direito.
    injector.key(A, Phase::Down, false).unwrap();
    injector.key(A, Phase::Down, true).unwrap();
    injector.key(A, Phase::Up, false).unwrap();
    tap(&mut injector, &[kb(0x28), kb(0x58)]);
    injector.key(kb(0xE5), Phase::Down, false).unwrap();
    tap(&mut injector, &[A]);
    injector.key(kb(0xE5), Phase::Up, false).unwrap();
    assert_eq!(
        lab.lines(),
        [
            r#"tecla KeyA desce 0 "a""#,
            r#"tecla KeyA desce 1 "a""#,
            r#"tecla KeyA sobe 0 """#,
            r#"tecla Enter desce 0 "\r""#,
            r#"tecla Enter sobe 0 """#,
            r#"tecla NumpadEnter desce 0 "\r""#,
            r#"tecla NumpadEnter sobe 0 """#,
            r#"tecla ShiftRight desce 0 """#,
            r#"tecla KeyA desce 0 "A""#,
            r#"tecla KeyA sobe 0 """#,
            r#"tecla ShiftRight sobe 0 """#,
        ]
    );

    // Num Lock e Pause dividem um código, e cada um tem de ser ele mesmo.
    tap(&mut injector, &[kb(0x53), kb(0x48)]);
    assert_eq!(
        lab.lines(),
        [
            r#"tecla NumLock desce 0 """#,
            r#"tecla NumLock sobe 0 """#,
            r#"tecla Pause desce 0 """#,
            r#"tecla Pause sobe 0 """#,
        ]
    );
    // O 4 do bloco numérico segue a trava: com ela é um número, sem ela é uma seta.
    tap(&mut injector, &[kb(0x5C), kb(0x53), kb(0x5C)]);
    assert_eq!(lab.text(), "4");

    // Botões, com arraste do esquerdo, em pixels exatos.
    let (left, top) = lab.corner();
    let go = |injector: &mut SendInputInjector, x: i32, y: i32| {
        let now = sys::cursor().unwrap();
        let (dx, dy) = (left + x - now.0, top + y - now.1);
        let sub = |pixels| i64::from(pixels) * 256;
        injector.move_by(sub(dx), sub(dy)).unwrap();
    };
    go(&mut injector, 100, 90);
    injector.button(button::LEFT, Phase::Down).unwrap();
    for step in 1..=20 {
        go(&mut injector, 100 + 10 * step, 90 + 5 * step);
    }
    injector.button(button::LEFT, Phase::Up).unwrap();
    let lines = lab.everything();
    let clicks: Vec<&String> = lines.iter().filter(|l| !is_pointer(l)).collect();
    assert_eq!(
        clicks,
        ["botao Left desce 100.0 90.0", "botao Left sobe 300.0 190.0"]
    );
    // Entre a descida e a subida, ela viu o ponteiro passar.
    let at = |end: &str| lines.iter().position(|l| l.contains(end)).unwrap();
    assert!(lines[at("desce")..at("sobe")].iter().any(|l| is_pointer(l)));

    for (button, name) in [
        (button::RIGHT, "Right"),
        (button::MIDDLE, "Middle"),
        (button::BACK, "Back"),
        (button::FORWARD, "Forward"),
    ] {
        injector.button(button, Phase::Down).unwrap();
        injector.button(button, Phase::Up).unwrap();
        assert_eq!(
            lab.lines(),
            [
                format!("botao {name} desce 300.0 190.0"),
                format!("botao {name} sobe 300.0 190.0"),
            ]
        );
    }

    // Um quarto de entalhe, um entalhe para baixo e um passo para a direita. A biblioteca de janelas
    // inverte o eixo horizontal.
    for (dx, dy, seen) in [(0, 30, "0 0.25"), (0, -120, "0 -1"), (60, 0, "-0.5 0")] {
        injector.scroll(dx, dy, ScrollUnit::Notch120).unwrap();
        assert_eq!(lab.lines(), [format!("roda linhas {seen}")]);
    }
}

#[test]
fn abnt2_produz_os_caracteres_do_teclado() {
    if !is_disposable() {
        return;
    }
    let Some(_stage) = stage() else { return };
    let lab = Lab::open();
    let _layout = Abnt2::on(lab.window);
    let mut injector = injector();
    let kb = KeyUsage::keyboard;
    // ç, barra e interrogação, ponto do numérico, til e acento agudo sobre letras.
    tap(&mut injector, &[kb(0x33), kb(0x87), kb(0x85)]);
    tap(&mut injector, &[kb(0x34), A, kb(0x2F), A]);
    injector.key(SHIFT, Phase::Down, false).unwrap();
    tap(&mut injector, &[kb(0x87), kb(0x33)]);
    injector.key(SHIFT, Phase::Up, false).unwrap();
    // AltGr+Q e AltGr+W: barra e interrogação para quem não tem a tecla.
    injector.key(kb(0xE6), Phase::Down, false).unwrap();
    tap(&mut injector, &[kb(0x14), kb(0x1A)]);
    injector.key(kb(0xE6), Phase::Up, false).unwrap();
    assert_eq!(lab.text(), "ç/.ãá?Ç/?");
    assert_eq!(pressed(), [0u32; 0], "nem o Ctrl que acompanha o AltGr");
}

/// Consome tudo e conta o que viu.
struct Echo(Sender<(Seen, bool)>);

impl Handler for Echo {
    fn keyboard(&self, event: &KeyEvent) -> Verdict {
        let _ = self.0.send((event.seen(), event.down));
        Verdict::Swallow
    }
    fn late(&self, _: bool) {}
    fn lost(&self, _: DeviceError) {}
    fn busy(&self) -> bool {
        false
    }
}

/// Ganchos que somem mesmo se o ensaio falhar no meio.
struct Echoing(Pump);

impl Drop for Echoing {
    fn drop(&mut self) {
        self.0.stop(Duration::ZERO);
    }
}

#[test]
fn cada_tecla_do_mapa_chega_como_ela_mesma() {
    let Some(_stage) = stage() else { return };
    let mut injector = injector();
    let (echo, seen) = channel();
    let options = Options {
        mouse: false,
        hotkey: None,
    };
    // Instalado depois, é chamado primeiro: nenhuma destas teclas chega ao sistema.
    let _echoing = Echoing(Pump::start(options, Box::new(Echo(echo))).unwrap());
    let mut costs = Vec::new();
    for entry in ALL {
        let started = Instant::now();
        let result = injector.key(entry.key, Phase::Down, false);
        let cost = started.elapsed();
        if entry.windows.to_native().is_none() {
            assert_eq!(result, Err(InjectError::Unmapped), "{}", entry.label);
            continue;
        }
        assert_eq!(result, Ok(()), "{}", entry.label);
        injector.key(entry.key, Phase::Up, false).unwrap();
        // A cerquilha ISO divide o código com a barra invertida.
        let expected = match entry.key.usage {
            0x32 if entry.key.page == KeyUsage::KEYBOARD_PAGE => KeyUsage::keyboard(0x31),
            _ => entry.key,
        };
        // Em alguns layouts o AltGr traz um Ctrl inventado.
        let is_real = |(seen, _): &(Seen, bool)| !matches!(seen, Seen::Invented(_));
        let got: Vec<_> = seen.try_iter().filter(is_real).collect();
        let key = Seen::Key(expected);
        assert_eq!(got, [(key, true), (key, false)], "{}", entry.label);
        costs.push(cost);
    }
    report(format_args!(
        "{} teclas aplicadas e vistas pelo gancho; custo de cada uma, com ele: {}",
        costs.len(),
        percentiles(costs)
    ));
}

#[test]
fn pause_sobe_com_o_codigo_da_descida_mesmo_sem_o_ctrl() {
    let Some(stage) = stage() else { return };
    let mut injector = injector();
    let [control, pause] = [0xE0, 0x48].map(KeyUsage::keyboard);
    injector.key(control, Phase::Down, false).unwrap();
    injector.key(pause, Phase::Down, false).unwrap();
    injector.key(control, Phase::Up, false).unwrap();
    injector.key(pause, Phase::Up, false).unwrap();
    // Com Ctrl ela tem outro código, que ficaria preso se a soltura viesse com o de sempre.
    const VK_CONTROL: usize = 0x11;
    const VK_CANCEL: usize = 0x03;
    stage.witness.expect(&[
        (WM_KEYDOWN, VK_CONTROL),
        (WM_KEYDOWN, VK_CANCEL),
        (WM_KEYUP, VK_CONTROL),
        (WM_KEYUP, VK_CANCEL),
    ]);
    assert_eq!(pressed(), [0u32; 0]);
}

#[test]
fn posicao_cai_no_pixel_certo() {
    let Some(_stage) = stage() else { return };
    let mut injector = injector();
    let monitors = injector.monitors();
    assert!(!monitors.is_empty() && monitors[0].primary);
    for monitor in &monitors {
        let (width, height) = (monitor.width as i32, monitor.height as i32);
        let (right, bottom) = (monitor.x + width - 1, monitor.y + height - 1);
        for (x, y, expected) in [
            (0, 0, (monitor.x, monitor.y)),
            (u32::MAX, 0, (right, monitor.y)),
            (0, u32::MAX, (monitor.x, bottom)),
            (u32::MAX, u32::MAX, (right, bottom)),
        ] {
            injector.move_to(monitor.index, x, y).unwrap();
            assert_eq!(sys::cursor(), Some(expected));
        }
        // Cada pixel de uma linha tem uma posição normalizada que volta a ele.
        for pixel in (0..width).step_by(7) {
            let share = f64::from(pixel) / f64::from(width - 1) * f64::from(u32::MAX);
            injector.move_to(monitor.index, share as u32, 0).unwrap();
            assert_eq!(sys::cursor(), Some((monitor.x + pixel, monitor.y)));
        }
    }
    let missing = monitors.len() as u8;
    assert_eq!(injector.move_to(missing, 0, 0), Err(InjectError::Unmapped));
}

#[test]
fn deslocamento_e_exato_em_qualquer_configuracao() {
    let Some(_stage) = stage() else { return };
    let mut injector = injector();
    let (x, y) = sys::cursor().unwrap();
    for (dx, dy, expected) in [
        (10 * 256, -7 * 256, (10, -7)),
        // Meio pixel, duas vezes.
        (128, -128, (10, -7)),
        (128, -128, (11, -8)),
        // Passos grandes, que a aceleração do ponteiro aumentaria.
        (90 * 256, 60 * 256, (101, 52)),
        (-101 * 256, -52 * 256, (0, 0)),
    ] {
        injector.move_by(dx, dy).unwrap();
        assert_eq!(sys::cursor(), Some((x + expected.0, y + expected.1)));
    }
    // Muitos passos, cada um exato.
    let mut costs = Vec::new();
    for step in 1..=250 {
        for sign in [1, -1] {
            let (dx, dy) = (sign * (step % 40 + 1), sign * (step % 7));
            let from = sys::cursor().unwrap();
            let started = Instant::now();
            injector
                .move_by(i64::from(dx) * 256, i64::from(dy) * 256)
                .unwrap();
            costs.push(started.elapsed());
            assert_eq!(sys::cursor(), Some((from.0 + dx, from.1 + dy)));
        }
    }
    report(format_args!("custo de mover: {}", percentiles(costs)));
    // Na borda ele para, sem erro.
    injector.move_by(-1_000_000 * 256, 0).unwrap();
    let (left, _) = sys::cursor().unwrap();
    assert!(sys::monitors().iter().any(|monitor| monitor.x == left));
    report(format_args!(
        "configuração do ponteiro 1:1: {}",
        sys::pointer_is_linear()
    ));
}

#[test]
fn roda_vai_inteira_e_fina_nos_dois_eixos() {
    let Some(stage) = stage() else { return };
    let mut injector = injector();
    let (notch, pixels) = (ScrollUnit::Notch120, ScrollUnit::Subpixel);
    let (up, side) = (WM_MOUSEWHEEL, WM_MOUSEHWHEEL);
    let word = |value: i32| value as u16 as usize;
    // Uma de cada vez: o Windows soma rolagens iguais que o aplicativo ainda não leu.
    for (dx, dy, unit, expected) in [
        (0, 1, notch, &[(up, 1)][..]),
        (-45, 0, notch, &[(side, word(-45))]),
        (120, -240, notch, &[(up, word(-240)), (side, 120)]),
        // Cem pixels são um entalhe, e a fração espera.
        (0, 256, pixels, &[(up, 1)]),
        (0, 0, notch, &[]),
        // Mais do que cabe em uma mensagem: é cortado, e não vira para o outro lado.
        (0, 40_000, notch, &[(up, 32_760)]),
    ] {
        injector.scroll(dx, dy, unit).unwrap();
        stage.witness.expect(expected);
    }
}

#[test]
fn botoes_trocados_sao_desfeitos_antes_de_aplicar() {
    // `SendInput` fala do botão físico, e a troca acontece depois dele.
    for button in 1..=5 {
        let same = button_event(button, false).unwrap();
        let swapped = button_event(button, true).unwrap();
        match button {
            1 | 2 => assert_eq!(swapped, button_event(3 - button, false).unwrap()),
            _ => assert_eq!(same, swapped),
        }
    }
    assert_eq!(button_event(0, false), None);
    assert_eq!(button_event(6, false), None);
}

/// Quantos eventos de cada chamada o sistema simulado aceita.
static ACCEPTED: AtomicUsize = AtomicUsize::new(usize::MAX);

fn accept_some(inputs: &[INPUT]) -> usize {
    match ACCEPTED.load(Ordering::Relaxed).min(inputs.len()) {
        0 => 0,
        some => sys::send(&inputs[..some]),
    }
}

/// Recusa a tecla C, que tem o scan code 0x2E, e aceita o resto.
fn refuse_c(inputs: &[INPUT]) -> usize {
    // SAFETY: só teclado passa por aqui neste ensaio.
    let scan = unsafe { inputs[0].Anonymous.ki.wScan };
    if scan == 0x2E { 0 } else { sys::send(inputs) }
}

#[test]
fn aceite_parcial_ou_nenhum_nao_vira_sucesso() {
    let Some(stage) = stage() else { return };
    let mut injector = injector().with_sender(accept_some);
    let notch = ScrollUnit::Notch120;
    ACCEPTED.store(1, Ordering::Relaxed);
    assert_eq!(injector.scroll(120, 120, notch), Err(InjectError::Partial));
    ACCEPTED.store(0, Ordering::Relaxed);
    assert_eq!(injector.scroll(120, 120, notch), Err(InjectError::Rejected));
    let refused = Err(InjectError::Rejected);
    assert_eq!(injector.key(A, Phase::Down, false), refused);
    assert_eq!(injector.button(1, Phase::Down), refused);
    assert_eq!(injector.move_by(2_560, 0), refused);
    assert_eq!(injector.button(9, Phase::Down), Err(InjectError::Unmapped));
    let brightness = KeyUsage::consumer(0x6F);
    let unmapped = Err(InjectError::Unmapped);
    assert_eq!(injector.key(brightness, Phase::Down, false), unmapped);
    stage.witness.expect(&[(WM_MOUSEWHEEL, 120)]);
}

/// Quem recebe, com o adaptador de verdade.
struct Session {
    receiver: Receiver<SendInputInjector>,
    seq: u32,
}

impl Session {
    fn open(injector: SendInputInjector) -> Self {
        let limits = Limits::default();
        let start = Duration::ZERO;
        Self {
            receiver: Receiver::open(1, PointerMode::Relative, injector, limits, start),
            seq: 0,
        }
    }

    fn send(&mut self, body: impl FnOnce(Anchor) -> Body) -> Result<(), StopReason> {
        self.seq += 1;
        let packet = Packet {
            generation: 1,
            seq: self.seq,
            body: body(Anchor::Relative {
                motion_seq: 0,
                total_x: 0,
                total_y: 0,
            }),
        };
        let bytes = packet.encode().unwrap();
        let now = Duration::from_millis(1);
        self.receiver.packet(now, Lane::Input, &bytes).map(drop)
    }

    fn press(&mut self, key: KeyUsage) -> Result<(), StopReason> {
        let phase = Phase::Down;
        self.send(|anchor| Body::Key { anchor, key, phase })
    }

    fn click(&mut self, button: u8) -> Result<(), StopReason> {
        let phase = Phase::Down;
        self.send(|anchor| Body::Button {
            anchor,
            button,
            phase,
        })
    }
}

#[test]
fn quem_recebe_solta_so_o_que_pressionou() {
    let Some(stage) = stage() else { return };
    // Outro programa segura B o tempo todo.
    down(SCAN_B);
    let mut session = Session::open(injector());
    session.press(SHIFT).unwrap();
    session.press(A).unwrap();
    session.click(5).unwrap();
    assert!(sys::is_down(VK_A as u32) && sys::is_down(0x06) && sys::is_down(0xA0));
    // Silêncio: ninguém manda uma mensagem final.
    let late = session.receiver.tick(Duration::from_secs(1));
    assert_eq!(late, Err(StopReason::Timeout));
    assert_eq!(pressed(), [VK_B as u32]);
    up(SCAN_B);
    stage.witness.expect(&[
        (WM_KEYDOWN, VK_B),
        (WM_KEYDOWN, 0x10),
        (WM_KEYDOWN, VK_A),
        (WM_XBUTTONDOWN, 2),
        (WM_XBUTTONUP, 2),
        (WM_KEYUP, VK_A),
        (WM_KEYUP, 0x10),
        (WM_KEYUP, VK_B),
    ]);
}

#[test]
fn recusa_no_meio_limpa_so_o_que_foi_aplicado() {
    let Some(stage) = stage() else { return };
    let mut session = Session::open(injector().with_sender(refuse_c));
    session.press(A).unwrap();
    session.press(B).unwrap();
    assert_eq!(session.press(C), Err(StopReason::InjectionLost));
    let closed = Status::Closed(StopReason::InjectionLost);
    assert_eq!(session.receiver.status(), closed);
    assert_eq!(session.press(A), Err(StopReason::InjectionLost));
    assert_eq!(pressed(), [0u32; 0]);
    // O sistema recusou C na descida e na soltura. Só ela continua registrada, e nada é solto duas vezes.
    let again = session.receiver.close(StopReason::ReceiverStop);
    let only_c = Released {
        failed: 1,
        ..Released::default()
    };
    assert_eq!(again, only_c);
    stage.witness.expect(&[
        (WM_KEYDOWN, VK_A),
        (WM_KEYDOWN, VK_B),
        (WM_KEYUP, VK_B),
        (WM_KEYUP, VK_A),
    ]);
}

#[test]
fn plataforma_abre_e_respeita_a_desistencia() {
    let Some(_stage) = stage() else { return };
    let here = std::thread::current().id();
    let code = crate::run(move |platform| {
        assert_eq!(std::thread::current().id(), here, "roda aqui mesmo");
        let cancel = Cancel::default();
        let injector = platform.injector(&cancel).unwrap();
        let RepeatOwner::Receiver { delay, interval } = injector.repeat() else {
            panic!("quem recebe repete");
        };
        assert!((250..=1_000).contains(&delay.as_millis()));
        assert!((33..=400).contains(&interval.as_millis()));
        cancel.cancel();
        assert_eq!(
            platform.injector(&cancel).err(),
            Some(DeviceError::Declined)
        );
        assert!(platform.capture().is_ok() && platform.local_watch().is_ok());
        assert_eq!(platform.diagnosis().session(), SessionKind::WindowsDesktop);
        7
    });
    assert_eq!(code, 7);
}
