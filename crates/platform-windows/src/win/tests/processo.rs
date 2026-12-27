//! Morte do processo e diferença de privilégio, com um segundo processo de verdade.

use super::*;

use std::fmt::Debug;
use std::io::{BufRead, BufReader};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use kkvm_platform::{
    Availability, Cancel, DeviceError, Function, InjectError, Injector, Limitation, Missing,
    Platform, Purpose, SessionKind,
};
use windows_sys::Win32::Foundation::GENERIC_ALL;
use windows_sys::Win32::Security::{
    CreateWellKnownSid, SID_AND_ATTRIBUTES, SetTokenInformation, TOKEN_ADJUST_DEFAULT,
    TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenIntegrityLevel, WinMediumLabelSid,
};
use windows_sys::Win32::System::StationsAndDesktops::{
    CreateWindowStationW, SetProcessWindowStation,
};
use windows_sys::Win32::System::SystemServices::SE_GROUP_INTEGRITY;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_LEFTDOWN;

use super::aplicacao::injector;
use super::captura::start;
use super::observacao::watch;
use crate::win::Windows;

const SHIFT: KeyUsage = KeyUsage::keyboard(0xE1);
const VK_LSHIFT: u32 = 0xA0;
const VK_XBUTTON2: u32 = 0x06;

/// Diz ao outro processo o papel dele.
const ROLE: &str = "KKVM_PAPEL";
/// Atende às ordens.
const AGENT: &str = "agente";
/// Rebaixa a si mesmo e abre um agente, que nasce com o privilégio de um programa comum.
const LOWERED: &str = "rebaixado";
/// Fica sem área de trabalho, como um serviço.
const SERVICE: &str = "serviço";

/// Este mesmo executável, em outro processo.
fn myself(role: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    let name = concat!(module_path!(), "::outro_processo");
    // O nome do ensaio não traz o do crate.
    let name = name.split_once("::").unwrap().1;
    command
        .args(["--exact", name, "--ignored", "--nocapture"])
        .env(ROLE, role);
    command
}

struct Other {
    process: Child,
    orders: Option<ChildStdin>,
    answers: BufReader<ChildStdout>,
}

impl Other {
    fn open(role: &str) -> Self {
        let mut process = myself(role)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        Self {
            orders: process.stdin.take(),
            answers: BufReader::new(process.stdout.take().unwrap()),
            process,
        }
    }

    #[track_caller]
    fn ask(&mut self, order: &str) -> String {
        writeln!(self.orders.as_mut().unwrap(), "{order}").unwrap();
        self.answer()
    }

    #[track_caller]
    fn answer(&mut self) -> String {
        loop {
            let mut line = String::new();
            let read = self.answers.read_line(&mut line).unwrap();
            assert_ne!(read, 0, "o outro processo terminou antes de responder");
            if let Some(answer) = line.strip_prefix("= ") {
                return answer.trim_end().to_owned();
            }
        }
    }

    /// Sem aviso nenhum, como em uma queda.
    fn kill(mut self) {
        self.process.kill().unwrap();
        self.process.wait().unwrap();
    }
}

impl Drop for Other {
    fn drop(&mut self) {
        // Sem mais ordens, ele termina sozinho.
        self.orders = None;
        let _ = self.process.wait();
    }
}

#[test]
#[ignore = "papel do outro processo, aberto pelos ensaios deste arquivo"]
fn outro_processo() {
    match std::env::var(ROLE).as_deref() {
        Ok(AGENT) => serve(),
        Ok(LOWERED) => {
            lower();
            assert!(myself(AGENT).status().unwrap().success());
        }
        Ok(SERVICE) => have_no_desktop(),
        _ => {}
    }
}

/// Baixa a integridade deste processo para a dos programas comuns. As janelas dele não mudam, mas
/// quem ele abrir já nasce assim.
fn lower() {
    let mut token = null_mut();
    let mut sid = [0u32; 17];
    let mut size = size_of_val(&sid) as u32;
    // SAFETY: cada ponteiro é de uma variável viva durante a chamada, com o tamanho informado. A
    // ficha é a deste processo, que termina logo depois.
    unsafe {
        let access = TOKEN_ADJUST_DEFAULT | TOKEN_QUERY;
        assert_ne!(OpenProcessToken(GetCurrentProcess(), access, &mut token), 0);
        let place = sid.as_mut_ptr().cast();
        assert_ne!(
            CreateWellKnownSid(WinMediumLabelSid, null_mut(), place, &mut size),
            0
        );
        let label = TOKEN_MANDATORY_LABEL {
            Label: SID_AND_ATTRIBUTES {
                Sid: place,
                Attributes: SE_GROUP_INTEGRITY as u32,
            },
        };
        let total = size_of_val(&label) as u32 + size;
        let label = (&raw const label).cast();
        assert_ne!(
            SetTokenInformation(token, TokenIntegrityLevel, label, total),
            0
        );
    }
}

/// Troca a estação de janelas deste processo por uma sem tela, e confere que nada começa.
fn have_no_desktop() {
    // SAFETY: a estação não tem nome e some com este processo.
    unsafe {
        let station = CreateWindowStationW(null(), 0, GENERIC_ALL, null());
        assert_ne!(SetProcessWindowStation(station), 0);
    }
    let refused = Some(DeviceError::Unsupported);
    assert_eq!(Windows.capture().err(), refused);
    assert_eq!(Windows.injector(&Cancel::default()).err(), refused);
    assert_eq!(Windows.local_watch().err(), refused);
    let diagnosis = Windows.diagnosis();
    assert_eq!(diagnosis.session(), SessionKind::None);
    let missing = Availability::Unavailable(Missing::GraphicalSession);
    for function in [Function::Control, Function::Receive, Function::ShareScreen] {
        assert_eq!(diagnosis.check(function).availability, missing);
    }
}

/// Aplica com uma janela de mais privilégio na frente, visível em uma só das duas conferências: ela
/// chega logo depois da primeira ou sai logo antes da segunda.
fn send_across(inputs: &[INPUT]) -> usize {
    let blocked = || sys::outranks(sys::foreground());
    let leaving = blocked();
    let sent = if leaving { sys::send(inputs) } else { 0 };
    println!("\n= no meio");
    eventually("troca da janela na frente", || blocked() != leaving);
    if leaving { sent } else { sys::send(inputs) }
}

fn say(result: Result<(), impl Debug>) -> String {
    match result {
        Ok(()) => "ok".into(),
        Err(error) => format!("{error:?}"),
    }
}

/// Aplica com o que já estiver aberto, ou abre como a plataforma abre.
fn apply(
    applier: &mut Option<Box<dyn Injector>>,
    act: impl FnOnce(&mut dyn Injector) -> Result<(), InjectError>,
) -> String {
    let opened = match applier {
        Some(opened) => opened,
        None => match Windows.injector(&Cancel::default()) {
            Ok(opened) => applier.insert(opened),
            Err(error) => return format!("não abriu: {error:?}"),
        },
    };
    say(act(opened.as_mut()))
}

/// O agente: captura e aplica conforme as ordens, uma por linha.
fn serve() {
    let _limit = Limit::start();
    see_real_pixels();
    let tap = Recorder::new(true);
    let mut capture = None;
    let mut watching = None;
    let mut applier: Option<Box<dyn Injector>> = None;
    let mut crossed = None;
    let mut window = None;
    for order in std::io::stdin().lines().map_while(Result::ok) {
        let answer = match order.as_str() {
            "janela" => {
                let opened = Witness::open(820, 190);
                window.insert(opened).window.to_string()
            }
            "recebidas" => {
                let count = |it: &Witness| it.seen.lock().unwrap().len();
                window.as_ref().map_or(0, count).to_string()
            }
            "capturar" => {
                drop(capture.take());
                tap.take();
                let result = start(Purpose::Control, F8, Arc::clone(&tap) as _);
                say(result.map(|running| capture = Some(running)))
            }
            "vistos" => {
                let is_input = |got: &Got| !matches!(got, Got::State(_));
                tap.take()
                    .iter()
                    .filter(|got| is_input(got))
                    .count()
                    .to_string()
            }
            "caiu" => {
                let partial = TapState::Lost(DeviceError::Partial);
                tap.has(Got::State(partial)).to_string()
            }
            "vigiar" => {
                watching = Some(watch());
                "ok".into()
            }
            "trocas" => watching
                .as_ref()
                .map_or(0, |(_, desk)| desk.changes())
                .to_string(),
            "digitar" => apply(&mut applier, |it| {
                it.key(A, Phase::Down, false)?;
                it.key(A, Phase::Up, false)
            }),
            // Separado da soltura, que também é recusada e esconderia uma descida aceita por engano.
            "descer" => apply(&mut applier, |it| it.key(A, Phase::Down, false)),
            "mover" => apply(&mut applier, |it| it.move_by(256, 0)),
            "segurar" => apply(&mut applier, |it| {
                it.key(SHIFT, Phase::Down, false)?;
                it.button(5, Phase::Down)
            }),
            // Como quem recebe faz ao terminar: tenta tudo, mesmo que algo falhe.
            "soltar" => apply(&mut applier, |it| {
                let key = it.key(SHIFT, Phase::Up, false);
                let button = it.button(5, Phase::Up);
                key.and(button)
            }),
            "soltar no meio" => {
                let applier = crossed.get_or_insert_with(|| injector().with_sender(send_across));
                say(applier.key(SHIFT, Phase::Up, false))
            }
            "clicar" => apply(&mut applier, |it| it.button(4, Phase::Down)),
            "limites" => {
                let known = |list: Vec<Limitation>| list.contains(&Limitation::HigherPrivilege);
                let capture = Windows.capture().unwrap().limitations();
                known(capture).to_string()
            }
            other => panic!("ordem desconhecida: {other}"),
        };
        println!("\n= {answer}");
    }
}

#[test]
fn processo_sem_area_de_trabalho_nao_comeca_nada() {
    assert!(myself(SERVICE).status().unwrap().success());
}

#[test]
fn matar_o_processo_devolve_teclado_e_mouse() {
    let Some(stage) = stage() else { return };
    let mut other = Other::open(AGENT);
    assert_eq!(other.ask("capturar"), "ok");
    let before = sys::cursor().unwrap();
    strike(SCAN_A, false);
    nudge(30, 0);
    assert_eq!(other.ask("vistos"), "3");
    assert_eq!(sys::cursor(), Some(before));
    other.kill();
    let started = Instant::now();
    strike(SCAN_B, false);
    stage.witness.wait_for((WM_KEYUP, VK_B));
    report(format_args!(
        "primeira tecla depois da morte do processo: {} us até o aplicativo",
        started.elapsed().as_micros()
    ));
    nudge(30, 0);
    assert!(sys::cursor().unwrap().0 > before.0);
    // A tecla consumida antes também não aparece depois.
    stage
        .witness
        .expect(&[(WM_KEYDOWN, VK_B), (WM_KEYUP, VK_B)]);
}

#[test]
fn o_que_o_processo_morto_segurava_outro_precisa_soltar() {
    let Some(_stage) = stage() else { return };
    let mut other = Other::open(AGENT);
    assert_eq!(other.ask("segurar"), "ok");
    other.kill();
    sleep(Duration::from_millis(500));
    let stuck = sys::is_down(VK_LSHIFT) && sys::is_down(VK_XBUTTON2);
    assert!(stuck, "o Windows não solta sozinho");
    let mut injector = injector();
    assert_eq!(
        injector.held_locally(SHIFT),
        None,
        "não há como saber quem é"
    );
    injector.key(SHIFT, Phase::Up, false).unwrap();
    injector.button(5, Phase::Up).unwrap();
    assert_eq!(pressed(), [0u32; 0]);
}

/// Um ponto sobre a janela do palco e outro sobre a do agente.
const HIGH: (i32, i32) = (500, 375);
const COMMON: (i32, i32) = (915, 375);

/// Um agente comum diante de uma janela com mais privilégio que ele: a do palco.
fn ranks() -> Option<(Stage, Other)> {
    let stage = stage()?;
    if !sys::is_elevated() {
        println!("pulado: só um administrador consegue montar a diferença de privilégio.");
        return None;
    }
    Some((stage, Other::open(LOWERED)))
}

/// Abre a janela do agente, na frente e com o ponteiro em cima.
fn show_common(other: &mut Other) -> HWND {
    let window = other.ask("janela").parse::<isize>().unwrap() as HWND;
    bring_to_front(window);
    put_cursor(COMMON.0, COMMON.1);
    window
}

#[test]
fn janela_com_mais_privilegio_encerra_a_captura() {
    let Some((stage, mut other)) = ranks() else {
        return;
    };
    assert_eq!(other.ask("limites"), "true", "a pessoa é avisada antes");
    assert_eq!(other.ask("capturar"), "Partial", "na frente, nem começa");
    let common = show_common(&mut other);
    assert_eq!(other.ask("capturar"), "ok");
    nudge(1, 0);
    assert_eq!(other.ask("vistos"), "1");
    sleep(Duration::from_millis(600));
    assert_eq!(other.ask("caiu"), "false");

    // O clique vai para quem está sob o ponteiro. Se a janela ali tem mais privilégio, ele nem passa
    // pelo gancho: a captura não pode esperar por ele.
    put_cursor(HIGH.0, HIGH.1);
    eventually("perda percebida", || other.ask("caiu") == "true");
    assert_eq!(other.ask("capturar"), "ok");
    nudge(1, 0);
    assert_eq!(other.ask("caiu"), "true", "no primeiro movimento");
    assert_eq!(other.ask("capturar"), "ok");
    strike(SCAN_A, false);
    assert_eq!(other.ask("caiu"), "true", "na primeira tecla");
    // Só escapa um clique que venha antes de tudo. Ele age aqui, mas traz a janela para a frente, e
    // isso encerra.
    assert_eq!(other.ask("capturar"), "ok");
    for flags in [MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP] {
        sys::send(&[sys::mouse_input(0, 0, 0, flags, OTHER)]);
    }
    eventually("perda percebida", || other.ask("caiu") == "true");
    assert_eq!(other.ask("vistos"), "0");
    stage
        .witness
        .expect(&[(WM_LBUTTONDOWN, 0), (WM_LBUTTONUP, 0)]);

    // Ela vem para a frente no meio do uso, longe do ponteiro.
    bring_to_front(common);
    put_cursor(COMMON.0, COMMON.1);
    assert_eq!(other.ask("capturar"), "ok");
    nudge(1, 0);
    bring_to_front(stage.witness.window as HWND);
    eventually("perda percebida", || other.ask("caiu") == "true");
    stage.witness.expect(&[]);
}

#[test]
fn janela_com_mais_privilegio_nao_vira_falso_sucesso() {
    let Some((stage, mut other)) = ranks() else {
        return;
    };
    assert_eq!(other.ask("digitar"), "não abriu: Partial");
    let common = show_common(&mut other);
    assert_eq!(other.ask("digitar"), "ok");
    eventually("tecla recebida", || other.ask("recebidas") == "2");
    // Só sob o ponteiro, ela já descartaria o clique.
    put_cursor(HIGH.0, HIGH.1);
    assert_eq!(other.ask("clicar"), "Rejected");
    assert_eq!(pressed(), [0u32; 0]);

    // Ela vem para a frente com uma tecla e um botão mantidos, no meio de uma soltura.
    put_cursor(COMMON.0, COMMON.1);
    assert_eq!(other.ask("vigiar"), "ok");
    assert_eq!(other.ask("segurar"), "ok");
    assert_eq!(other.ask("trocas"), "0");
    assert_eq!(other.ask("soltar no meio"), "no meio");
    bring_to_front(stage.witness.window as HWND);
    assert_eq!(other.answer(), "Rejected", "ela chegou");
    // Quem recebe é avisado: sem ver o teclado físico, a sessão não pode continuar.
    eventually("sessão encerrada", || other.ask("trocas") == "1");
    for order in ["descer", "mover", "soltar"] {
        assert_eq!(other.ask(order), "Rejected", "{order}");
    }
    stage.witness.expect(&[]);
    // E sai no meio de outra.
    assert_eq!(other.ask("soltar no meio"), "no meio");
    bring_to_front(common);
    assert_eq!(other.answer(), "Rejected", "ela saiu");
    assert!(sys::is_down(VK_LSHIFT), "ninguém comum solta com ela ali");
    // Longe dela, uma nova tentativa solta.
    assert_eq!(other.ask("soltar"), "ok");
    assert_eq!(pressed(), [0u32; 0]);
}
