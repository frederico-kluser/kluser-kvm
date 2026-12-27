//! Cada ensaio e o que ele prova.

use crate::editor::editor;
use crate::fisico::Hardware;
use crate::janela::Lab;
use kkvm_guard::{Captured, ExitCause, Gate, GateReader, Rehearsal, Totals};
use kkvm_platform::{
    Cancel, Capture, CaptureOptions, DeviceError, InjectError, Injector, KeyUsage, LocalSink,
    Phase, Platform, Purpose, ScrollUnit, Tap, TapState, Verdict,
};
use objc2_app_kit::{NSWorkspace, NSWorkspaceWillSleepNotification};
use objc2_core_graphics::{CGEvent, CGEventSource, CGEventSourceStateID};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

type Scenario = fn(Box<dyn Platform>);

/// Só com a janela de ensaio. É o que `todos` roda.
const SCENARIOS: [(&str, Scenario); 8] = [
    ("captura", captura),
    ("senha", senha),
    ("interrupcao", interrupcao),
    ("travado", travado),
    ("morte", morte),
    ("aplicacao", aplicacao),
    ("presa", presa),
    ("parada", parada),
];

const OTHERS: [(&str, Scenario); 19] = [
    ("x-eco", crate::provisorio::eco),
    ("x-trava", crate::provisorio::trava),
    ("x-caps", crate::provisorio::caps),
    ("x-janelas", crate::provisorio::janelas),
    ("x-dedos", crate::provisorio::dedos),
    ("x-atalhos-fisicos", crate::provisorio::atalhos_fisicos),
    ("x-telas", crate::provisorio::telas),
    ("x-geometria", crate::provisorio::geometria),
    ("x-custo", crate::provisorio::custo),
    ("x-atalhos", crate::provisorio::atalhos),
    ("x-midia", crate::provisorio::midia),
    ("x-sem-permissao", crate::provisorio::sem_permissao),
    ("x-tela-apagada", crate::provisorio::tela_apagada),
    ("x-bloqueio", crate::provisorio::bloqueio),
    (
        "filho-sem-permissao",
        crate::provisorio::filho_sem_permissao,
    ),
    // Abre o TextEdit.
    ("editor", editor),
    // Precisa de alguém no teclado.
    ("pessoa", pessoa),
    // Usados pelos de cima, em outro processo.
    ("filho-controla", filho_controla),
    ("filho-segura", filho_segura),
];

/// Declara que o uso recente foi de outro ensaio.
const AGAIN: &str = "KKVM_ENSAIO_SEGUIDO";

pub fn main() {
    let name = std::env::args().nth(1).unwrap_or_default();
    let child = name.starts_with("filho");
    if !child && name != "pessoa" && in_use() {
        println!("alguém está usando este computador; nada foi feito");
        std::process::exit(3);
    }
    if name == "todos" {
        std::process::exit(all());
    }
    let mut known = SCENARIOS.iter().chain(&OTHERS);
    let Some(&(_, scenario)) = known.find(|(n, _)| *n == name) else {
        println!(
            "ensaios: todos {:?} editor pessoa",
            SCENARIOS.map(|(n, _)| n)
        );
        std::process::exit(2);
    };
    std::thread::spawn(|| {
        sleep(Duration::from_secs(25));
        println!("FALHOU: prazo vencido");
        std::process::exit(9);
    });
    std::process::exit(kkvm_platform_macos::run(move |platform| {
        scenario(platform);
        if !child {
            println!("ok");
        }
        0
    }));
}

/// Cada ensaio em um processo próprio, para nenhum herdar o estado do anterior.
fn all() -> i32 {
    let program = std::env::current_exe().expect("programa");
    let mut failed = Vec::new();
    for (name, _) in SCENARIOS {
        println!("--- {name}");
        let status = Command::new(&program).arg(name).env(AGAIN, "1").status();
        if !status.is_ok_and(|s| s.success()) {
            failed.push(name);
        }
    }
    if failed.is_empty() {
        return 0;
    }
    println!("FALHARAM: {failed:?}");
    1
}

/// Se houve uso há menos de um minuto. Os eventos simulados também contam, então quem roda vários
/// ensaios seguidos assume a responsabilidade com a variável.
fn in_use() -> bool {
    let idle = CGEventSource::seconds_since_last_event_type(
        CGEventSourceStateID::HIDSystemState,
        objc2_core_graphics::CGEventType(u32::MAX),
    );
    idle < 60.0 && std::env::var_os(AGAIN).is_none()
}

const fn key(usage: u16) -> KeyUsage {
    KeyUsage::keyboard(usage)
}

const A: (KeyUsage, u16) = (key(0x04), 0x00);
const B: (KeyUsage, u16) = (key(0x05), 0x0B);
const C: KeyUsage = key(0x06);
pub const D: (KeyUsage, u16) = (key(0x07), 0x02);
pub const F8: (KeyUsage, u16) = (key(0x41), 0x64);
const F9: (KeyUsage, u16) = (key(0x42), 0x65);
const SHIFT: (KeyUsage, u16) = (key(0xE1), 0x38);
pub const CAPS: KeyUsage = key(0x39);
/// A trava ligada, nas flags do sistema.
const LOCK: u64 = 0x1_0000;
pub const COMMAND: (KeyUsage, u16) = (key(0xE3), 0x37);
pub const TAB: (KeyUsage, u16) = (key(0x2B), 0x30);
pub const SPACE: (KeyUsage, u16) = (key(0x2C), 0x31);

pub fn cursor() -> (f64, f64) {
    let event = CGEvent::new(None).expect("evento");
    let at = CGEvent::location(Some(&event));
    (at.x, at.y)
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1_000.0
}

/// Se uma condição se cumpre a tempo.
pub fn within(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while !done() {
        if start.elapsed() > limit {
            return false;
        }
        sleep(Duration::from_millis(1));
    }
    true
}

/// Espera uma condição, com limite largo: quem falha é a condição, não a pressa.
pub fn until(what: &str, done: impl FnMut() -> bool) -> f64 {
    let start = Instant::now();
    assert!(
        within(Duration::from_secs(5), done),
        "não aconteceu: {what}"
    );
    ms(start)
}

/// A guarda de verdade, com o aviso do que o adaptador informou.
pub struct Guard {
    pub gate: Arc<Gate>,
    states: Mutex<Vec<(Instant, TapState)>>,
}

impl Guard {
    pub fn new() -> (Arc<Self>, GateReader) {
        let (gate, reader) = Gate::new(F8.0);
        let guard = Arc::new(Self {
            gate,
            states: Mutex::default(),
        });
        (guard, reader)
    }

    fn saw(&self, state: TapState) -> bool {
        self.states.lock().unwrap().iter().any(|(_, s)| *s == state)
    }

    pub fn lost(&self) -> Option<DeviceError> {
        self.states
            .lock()
            .unwrap()
            .iter()
            .find_map(|(_, s)| match s {
                TapState::Lost(reason) => Some(*reason),
                _ => None,
            })
    }
}

impl Tap for Guard {
    fn key(&self, key: KeyUsage, phase: Phase, repeat: Option<bool>) -> Verdict {
        self.gate.key(key, phase, repeat)
    }
    fn button(&self, button: u8, phase: Phase) -> Verdict {
        self.gate.button(button, phase)
    }
    fn motion(&self, dx: i32, dy: i32) -> Verdict {
        self.gate.motion(dx, dy)
    }
    fn scroll(&self, dx: i32, dy: i32, unit: ScrollUnit) -> Verdict {
        self.gate.scroll(dx, dy, unit)
    }
    fn unmapped(&self) -> Verdict {
        self.gate.unmapped()
    }
    fn state(&self, state: TapState) {
        self.states.lock().unwrap().push((Instant::now(), state));
        self.gate.state(state);
    }
}

fn options(purpose: Purpose) -> CaptureOptions {
    CaptureOptions {
        purpose,
        exit_key: F8.0,
    }
}

/// Ativa o controle na ordem do produto: captura no ar, tudo solto, e só então a guarda.
pub fn control(capture: &mut dyn Capture, guard: &Arc<Guard>) {
    guard.gate.accept_proof();
    capture
        .start(options(Purpose::Control), Arc::clone(guard) as _)
        .expect("captura");
    until("captura efetiva", || guard.saw(TapState::Engaged));
    until("teclado e mouse soltos", || capture.is_neutral());
    assert!(guard.gate.engage());
}

/// Sai pela tecla e espera o uso local voltar por inteiro.
pub fn leave(capture: &mut dyn Capture, guard: &Guard, hardware: Hardware) {
    hardware.tap(F8.1);
    until("saída", || guard.gate.exit_cause().is_some());
    capture.release();
    until("cauda vazia", || guard.gate.tail_finished());
    capture.stop();
}

/// Leva o ponteiro a um lugar da tela e espera ele chegar.
pub fn go(inject: &mut dyn Injector, to: (f64, f64)) {
    let from = cursor();
    let fixed = |points: f64| (points * 256.0) as i64;
    inject
        .move_by(fixed(to.0 - from.0), fixed(to.1 - from.1))
        .expect("ponteiro");
    until("ponteiro no lugar", || {
        let at = cursor();
        (at.0 - to.0).abs() < 1.0 && (at.1 - to.1).abs() < 1.0
    });
}

/// Nenhuma tecla, botão, rolagem ou movimento chegou à janela.
fn untouched(lab: &Lab, mark: usize) {
    let seen = lab.since(mark);
    assert!(seen.is_empty(), "vazou para este computador: {seen:?}");
}

/// Ensaio da saída, controle sem vazamento, deltas na borda, saída e volta ao uso normal.
fn captura(platform: Box<dyn Platform>) {
    let hardware = Hardware::open();
    let lab = Lab::open();
    let mut capture = platform.capture().expect("captura");

    let (guard, _reader) = Guard::new();
    assert!(guard.gate.rehearse());
    capture
        .start(options(Purpose::Rehearsal), Arc::clone(&guard) as _)
        .expect("ensaio da saída");
    until("ensaio no ar", || guard.saw(TapState::Engaged));
    let mark = lab.mark();
    hardware.tap(F8.1);
    until("saída comprovada", || {
        guard.gate.rehearsal() == Rehearsal::Proven
    });
    hardware.tap(D.1);
    lab.expect(mark, "tecla KeyD sobe");
    assert!(!lab.since(mark).iter().any(|l| l.contains("F8")));
    assert!(guard.gate.finish_rehearsal());
    capture.stop();
    println!("ensaio da saída: F8 comprovada, o resto do teclado seguiu normal");

    let (guard, mut reader) = Guard::new();
    // Longe das bordas: ali o primeiro passo é cortado.
    go(&mut *injector(&*platform), lab.spot());
    lab.settle();
    let before = cursor();
    control(&mut *capture, &guard);
    let mark = lab.mark();
    lab.check_front();
    hardware.tap(A.1);
    hardware.modifier(SHIFT.1, 0x2_0002);
    hardware.tap(B.1);
    hardware.modifier(SHIFT.1, 0);
    // Troca de aplicativo e busca: capturados, não acontecem aqui.
    hardware.modifier(COMMAND.1, 0x10_0008);
    hardware.tap(TAB.1);
    hardware.tap(SPACE.1);
    hardware.modifier(COMMAND.1, 0);
    for button in [0, 1] {
        hardware.button(button, true);
        hardware.button(button, false);
    }
    // Reproduzir/pausar: engolida, não abre nenhum tocador.
    hardware.media(16, true);
    hardware.media(16, false);
    hardware.wheel(1);
    // Bem além da borda: a tela não tem tantos pontos.
    const STEPS: i16 = 60;
    for _ in 0..STEPS {
        hardware.motion(97, -31);
        sleep(Duration::from_millis(2));
    }
    let mut edges = Vec::new();
    let mut moved = Totals::default();
    // O sistema arredonda o primeiro passo depois de o cursor mudar de lugar.
    let missing = |moved: Totals| {
        let expected = [i32::from(STEPS) * 97, i32::from(STEPS) * -31];
        let axes = [moved.x, moved.y].into_iter().zip(expected);
        axes.map(|(got, want)| (got - want * 256).abs()).max()
    };
    until("deslocamento inteiro, também além da borda", || {
        reader.drain(&mut |c| match c {
            Captured::Motion(totals) => moved = totals,
            other => edges.push(other),
        });
        missing(moved) <= Some(2 * 256)
    });
    let summary: Vec<String> = edges.iter().map(describe).collect();
    assert_eq!(
        summary,
        [
            "efetiva", "4+", "4-", "e1+", "5+", "5-", "e1-", "e3+", "2b+", "2b-", "2c+", "2c-",
            "e3-", "b1+", "b1-", "b2+", "b2-", "cd+", "cd-", "roda 120"
        ]
    );
    assert_eq!(cursor(), before, "o cursor saiu do lugar");
    // Tempo de sobra para um atalho do sistema aparecer.
    sleep(Duration::from_millis(500));
    untouched(&lab, mark);
    println!(
        "controle: {} transições e {STEPS} movimentos capturados, nenhum visto pela janela",
        edges.len() - 1
    );

    let asked = Instant::now();
    hardware.key(F8.1, true);
    until("saída", || guard.gate.exit_cause().is_some());
    let took = ms(asked);
    assert_eq!(guard.gate.exit_cause(), Some(ExitCause::ExitKey));
    capture.release();
    hardware.key(F8.1, false);
    hardware.tap(D.1);
    lab.expect(mark, "tecla KeyD sobe");
    until("cauda vazia", || guard.gate.tail_finished());
    capture.stop();
    guard.gate.reset();
    let seen = lab.since(mark);
    assert_eq!(
        seen.iter().filter(|l| l.starts_with("tecla")).count(),
        2,
        "{seen:?}"
    );
    println!("saída: {took:.1} ms entre a tecla simulada e o uso local de volta");

    // O primeiro movimento continua de onde o cursor estava, sem salto.
    sleep(Duration::from_millis(100));
    let start = cursor();
    assert!(
        (start.0 - before.0).abs() <= 1.0 && (start.1 - before.1).abs() <= 1.0,
        "{before:?} {start:?}"
    );
    hardware.motion(-20, 10);
    until("cursor livre", || cursor() != start);
    sleep(Duration::from_millis(50));
    let end = cursor();
    assert!(
        (end.0 - start.0 + 20.0).abs() <= 2.0 && (end.1 - start.1 - 10.0).abs() <= 2.0,
        "salto ao voltar: {start:?} {end:?}"
    );
    println!("cursor: parado no controle e sem salto ao voltar");
}

/// O que nenhum ensaio simula: teclado e mouse de verdade. A pessoa comprova a tecla de saída, usa
/// o controle por alguns segundos e sai. Só aparecem contagens.
fn pessoa(platform: Box<dyn Platform>) {
    let lab = Lab::open();
    let mut capture = platform.capture().expect("captura");
    let (guard, _reader) = Guard::new();
    assert!(guard.gate.rehearse());
    capture
        .start(options(Purpose::Rehearsal), Arc::clone(&guard) as _)
        .expect("ensaio da saída");
    println!("1. Aperte e solte F8 (em teclado Apple, Fn+F8).");
    let proven = within(Duration::from_secs(8), || {
        guard.gate.rehearsal() == Rehearsal::Proven
    });
    assert!(proven, "a tecla não chegou: {:?}", guard.gate.rehearsal());
    assert!(guard.gate.finish_rehearsal());
    capture.stop();

    let (guard, mut reader) = Guard::new();
    control(&mut *capture, &guard);
    let mark = lab.mark();
    println!("2. Digite, clique, role e leve o mouse além da borda. Nada deve acontecer aqui.");
    println!("   Depois aperte F8 de novo. O controle acaba sozinho em 10 s.");
    let (mut keys, mut buttons, mut wheels, mut moved) = (0, 0, 0, Totals::default());
    let left = within(Duration::from_secs(10), || {
        reader.drain(&mut |c| match c {
            Captured::Key { at, .. } => (keys, moved) = (keys + 1, at),
            Captured::Button { at, .. } => (buttons, moved) = (buttons + 1, at),
            Captured::Scroll { at, .. } => (wheels, moved) = (wheels + 1, at),
            Captured::Motion(at) => moved = at,
            Captured::Engaged => {}
        });
        guard.gate.exit_cause().is_some()
    });
    capture.release();
    let seen = lab.since(mark).len();
    println!(
        "capturados: {keys} de teclado, {buttons} de botão, {wheels} de rolagem, até {} por {} pontos",
        moved.x / 256,
        moved.y / 256
    );
    println!(
        "a janela viu {seen} eventos; saída: {:?}",
        guard.gate.exit_cause()
    );
    assert!(left, "F8 não encerrou");
    assert_eq!(seen, 0, "vazou para este computador");
    println!("3. Confira: o cursor não saiu do lugar, e o teclado e o mouse voltaram.");
}

pub fn describe(captured: &Captured) -> String {
    let sign = |phase: &Phase| if *phase == Phase::Down { '+' } else { '-' };
    match captured {
        Captured::Engaged => "efetiva".into(),
        Captured::Key { key, phase, .. } => format!("{:x}{}", key.usage, sign(phase)),
        Captured::Button { button, phase, .. } => format!("b{button}{}", sign(phase)),
        // O sinal depende da rolagem natural, que é da pessoa.
        Captured::Scroll { dx: 0, dy, .. } => format!("roda {}", dy.abs()),
        Captured::Scroll { .. } => "roda horizontal".into(),
        Captured::Motion(_) => "movimento".into(),
    }
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    pub safe fn EnableSecureEventInput() -> i32;
    pub safe fn DisableSecureEventInput() -> i32;
}

/// Um campo de senha esconde o teclado do tap: a saída continua funcionando e o controle acaba.
fn senha(platform: Box<dyn Platform>) {
    let hardware = Hardware::open();
    let lab = Lab::open();
    let mut capture = platform.capture().expect("captura");

    // Antes de o vigia perceber, só o atalho global vê a tecla.
    let (guard, _reader) = Guard::new();
    control(&mut *capture, &guard);
    EnableSecureEventInput();
    let asked = Instant::now();
    hardware.tap(F8.1);
    until("saída", || guard.gate.exit_cause().is_some());
    println!(
        "saída com entrada segura: {:?} em {:.1} ms",
        guard.gate.exit_cause(),
        ms(asked)
    );
    until("perda informada", || guard.lost().is_some());
    assert_eq!(guard.lost(), Some(DeviceError::Busy));
    assert_eq!(
        capture.start(options(Purpose::Control), Arc::clone(&guard) as _),
        Err(DeviceError::Busy),
        "não começa com um campo de senha em foco"
    );
    DisableSecureEventInput();

    // Sem ninguém tocar em nada, a perda é percebida e nada volta sozinho.
    let (guard, _reader) = Guard::new();
    control(&mut *capture, &guard);
    EnableSecureEventInput();
    let took = until("perda percebida", || guard.lost().is_some());
    DisableSecureEventInput();
    assert_eq!(guard.lost(), Some(DeviceError::Busy));
    println!("entrada segura percebida em {took:.0} ms");
    sleep(Duration::from_millis(500));
    let mark = lab.mark();
    lab.check_front();
    hardware.tap(D.1);
    lab.expect(mark, "tecla KeyD sobe");
    assert_eq!(guard.states.lock().unwrap().len(), 2, "voltou sozinho");
    println!("teclado de volta, sem reativar");
}

/// Suspensão, troca de usuário e desligamento encerram as três partes. O aviso é simulado dentro
/// deste processo: o computador não é suspenso.
fn interrupcao(platform: Box<dyn Platform>) {
    let _lab = Lab::open();
    let mut inject = injector(&*platform);
    let mut watch = platform.local_watch().expect("observação");
    let sink = Arc::new(Stop::default());
    watch.start(Arc::clone(&sink) as _).expect("observação");
    let mut capture = platform.capture().expect("captura");
    let (guard, _reader) = Guard::new();
    control(&mut *capture, &guard);
    // SAFETY: constante do AppKit, sem objeto associado.
    unsafe {
        NSWorkspace::sharedWorkspace()
            .notificationCenter()
            .postNotificationName_object(NSWorkspaceWillSleepNotification, None);
    }
    until("captura encerrada", || guard.lost().is_some());
    until("observação encerrada", || {
        *sink.changed.lock().unwrap() > 0
    });
    assert_eq!(guard.lost(), Some(DeviceError::SessionChanged));
    assert_eq!(
        inject.key(A.0, Phase::Down, false),
        Err(InjectError::Lost),
        "aplicou depois da interrupção"
    );
    sleep(Duration::from_millis(500));
    assert_eq!(guard.states.lock().unwrap().len(), 2, "voltou sozinho");
    assert_eq!(*sink.changed.lock().unwrap(), 1);
    println!("aviso de suspensão simulado: captura, observação e aplicação encerradas, uma vez");
}

/// Prende a thread do tap em uma tecla.
#[derive(Default)]
struct Sleepy {
    states: Mutex<Vec<TapState>>,
    keys: Mutex<u32>,
    entered: (Mutex<bool>, Condvar),
}

const NAP: Duration = Duration::from_secs(4);

impl Tap for Sleepy {
    fn key(&self, key: KeyUsage, _: Phase, _: Option<bool>) -> Verdict {
        *self.keys.lock().unwrap() += 1;
        if key == A.0 {
            *self.entered.0.lock().unwrap() = true;
            self.entered.1.notify_all();
            sleep(NAP);
        }
        Verdict::Swallow
    }
    fn button(&self, _: u8, _: Phase) -> Verdict {
        Verdict::Swallow
    }
    fn motion(&self, _: i32, _: i32) -> Verdict {
        Verdict::Swallow
    }
    fn scroll(&self, _: i32, _: i32, _: ScrollUnit) -> Verdict {
        Verdict::Swallow
    }
    fn unmapped(&self) -> Verdict {
        Verdict::Swallow
    }
    fn state(&self, state: TapState) {
        self.states.lock().unwrap().push(state);
    }
}

/// Com a thread da captura presa, o teclado volta pelo vigia, sem esperar por ela.
fn travado(platform: Box<dyn Platform>) {
    let hardware = Hardware::open();
    let lab = Lab::open();
    let mut capture = platform.capture().expect("captura");
    let tap = Arc::new(Sleepy::default());
    capture
        .start(options(Purpose::Control), Arc::clone(&tap) as _)
        .expect("captura");
    until("captura efetiva", || !tap.states.lock().unwrap().is_empty());
    let mark = lab.mark();
    lab.check_front();
    let asked = Instant::now();
    hardware.key(A.1, true);
    let mut entered = tap.entered.0.lock().unwrap();
    while !*entered {
        entered = tap.entered.1.wait(entered).unwrap();
    }
    drop(entered);
    // Digita até alguma tecla chegar à janela.
    let mut presses = 0;
    let back = loop {
        assert!(asked.elapsed() < NAP, "o teclado só voltou com a thread");
        hardware.tap(D.1);
        presses += 1;
        sleep(Duration::from_millis(20));
        if lab.since(mark).iter().any(|l| l.starts_with("tecla KeyD")) {
            break ms(asked);
        }
    };
    hardware.key(A.1, false);
    println!("teclado de volta em {back:.0} ms, com a thread presa por {NAP:?} ({presses} toques)");
    assert_eq!(tap.states.lock().unwrap().len(), 1, "avisou antes da hora");
    until("aviso de perda", || tap.states.lock().unwrap().len() == 2);
    assert_eq!(
        *tap.states.lock().unwrap(),
        [TapState::Engaged, TapState::Lost(DeviceError::Lost)]
    );
    capture.stop();
    let mark = lab.mark();
    hardware.tap(D.1);
    lab.expect(mark, "tecla KeyD sobe");
    println!("perda avisada uma vez, sem reativar");
}

/// Roda um dos ensaios em outro processo e espera ele dizer que está pronto.
fn child(name: &str) -> Child {
    let mut child = Command::new(std::env::current_exe().expect("programa"))
        .arg(name)
        .stdout(Stdio::piped())
        .spawn()
        .expect("processo filho");
    let mut line = String::new();
    let output = child.stdout.take().expect("saída do filho");
    BufReader::new(output).read_line(&mut line).expect("filho");
    assert_eq!(line.trim(), "pronto");
    child
}

/// Diz ao pai que pode seguir e espera ser morto.
fn ready_to_die() {
    println!("pronto");
    sleep(Duration::from_secs(20));
}

fn filho_controla(platform: Box<dyn Platform>) {
    let mut capture = platform.capture().expect("captura");
    let (guard, _reader) = Guard::new();
    control(&mut *capture, &guard);
    ready_to_die();
}

/// `SIGKILL` no meio do controle: teclado, mouse e cursor voltam sozinhos.
fn morte(_: Box<dyn Platform>) {
    let hardware = Hardware::open();
    let lab = Lab::open();
    let mut child = child("filho-controla");
    let before = cursor();
    let mark = lab.mark();
    lab.check_front();
    hardware.tap(A.1);
    for _ in 0..10 {
        hardware.motion(12, 0);
        sleep(Duration::from_millis(5));
    }
    sleep(Duration::from_millis(200));
    untouched(&lab, mark);
    assert_eq!(cursor(), before);
    hardware.key(B.1, true);
    child.kill().expect("SIGKILL");
    let killed = Instant::now();
    child.wait().expect("fim do filho");
    hardware.key(B.1, false);
    while !lab.since(mark).iter().any(|l| l.starts_with("tecla KeyD")) {
        assert!(killed.elapsed() < Duration::from_secs(5), "teclado preso");
        hardware.tap(D.1);
        sleep(Duration::from_millis(10));
    }
    println!("teclado de volta {:.0} ms depois do SIGKILL", ms(killed));
    hardware.motion(3, 0);
    until("cursor livre", || cursor() != before);
    sleep(Duration::from_millis(50));
    println!(
        "cursor livre; o primeiro movimento, de 3 pontos, o levou {:.0} pontos adiante",
        cursor().0 - before.0
    );
}

pub fn injector(platform: &dyn Platform) -> Box<dyn Injector> {
    platform.injector(&Cancel::default()).expect("aplicação")
}

/// Se um programa vê a tecla pressionada, e se ela parece física.
fn pressed(code: u16) -> (bool, bool) {
    (
        CGEventSource::key_state(CGEventSourceStateID::CombinedSessionState, code),
        CGEventSource::key_state(CGEventSourceStateID::HIDSystemState, code),
    )
}

/// Teclas, repetição, ponteiro, cliques, arraste e rolagem observados pela janela.
fn aplicacao(platform: Box<dyn Platform>) {
    let lab = Lab::open();
    let mut inject = injector(&*platform);
    let keys = |inject: &mut dyn Injector, list: &[(KeyUsage, Phase, bool)]| {
        for (key, phase, repeat) in list {
            inject.key(*key, *phase, *repeat).expect("tecla");
        }
    };
    use Phase::{Down, Up};
    let mark = lab.mark();
    keys(&mut *inject, &[(SHIFT.0, Down, false), (A.0, Down, false)]);
    until("tecla aplicada", || pressed(A.1).0);
    assert_eq!(pressed(A.1), (true, false), "pareceu uma tecla física");
    assert_eq!(inject.held_locally(A.0), Some(false));
    // O sistema descarta uma repetição que ainda espera na fila quando a tecla sobe.
    lab.expect(mark, "tecla KeyA desce 0");
    keys(&mut *inject, &[(A.0, Down, true)]);
    lab.expect(mark, "tecla KeyA desce 1");
    keys(
        &mut *inject,
        &[
            (A.0, Up, false),
            (SHIFT.0, Up, false),
            (B.0, Down, false),
            (B.0, Up, false),
        ],
    );
    lab.expect(mark, "tecla KeyB sobe");
    let seen: Vec<String> = lab
        .since(mark)
        .into_iter()
        .filter(|l| l.starts_with("tecla"))
        .collect();
    assert_eq!(
        seen,
        [
            r#"tecla ShiftLeft desce 0 """#,
            r#"tecla KeyA desce 0 "A""#,
            r#"tecla KeyA desce 1 "A""#,
            r#"tecla KeyA sobe 0 """#,
            r#"tecla ShiftLeft sobe 0 """#,
            r#"tecla KeyB desce 0 "b""#,
            r#"tecla KeyB sobe 0 """#,
        ]
    );
    println!("teclas: maiúscula, repetição e solturas observadas; o estado físico não mudou");
    let mark = lab.mark();
    let locked = || CGEventSource::flags_state(CGEventSourceStateID::HIDSystemState).0 & LOCK != 0;
    assert!(!locked(), "desligue o Caps Lock antes do ensaio");
    let mut tap = |key| keys(&mut *inject, &[(key, Down, false), (key, Up, false)]);
    for (key, on) in [(A.0, true), (B.0, false)] {
        tap(CAPS);
        tap(key);
        until("a trava de Caps Lock", || locked() == on);
    }
    // Dois toques sem pausa se desfazem.
    [CAPS, CAPS, C].into_iter().for_each(&mut tap);
    lab.expect(mark, "tecla KeyC sobe");
    for letter in [
        r#"KeyA desce 0 "A""#,
        r#"KeyB desce 0 "b""#,
        r#"KeyC desce 0 "c""#,
    ] {
        lab.expect(mark, &format!("tecla {letter}"));
    }
    sleep(Duration::from_millis(500));
    assert!(!locked(), "a trava ficou ligada");
    println!("Caps Lock: a trava ligou, desligou, e dois toques seguidos se desfizeram");

    lab.check_front();
    let monitors = inject.monitors();
    println!("telas: {monitors:?}");
    let screen = monitors[0];
    let normal = |at: f64, origin: i32, size: u32| {
        ((at - f64::from(origin)) / f64::from(size - 1) * f64::from(u32::MAX)) as u32
    };
    let (x, y) = lab.spot();
    let mark = lab.mark();
    inject
        .move_to(
            0,
            normal(x, screen.x, screen.width),
            normal(y, screen.y, screen.height),
        )
        .expect("posição");
    lab.expect(mark, "ponteiro");
    let (cx, cy) = cursor();
    assert!((cx - x).abs() < 1.0 && (cy - y).abs() < 1.0, "{cx} {cy}");
    // Duplo clique, e arraste com o botão direito em passos de meio ponto.
    let mark = lab.mark();
    for phase in [Down, Up, Down, Up] {
        inject.button(1, phase).expect("botão");
    }
    inject.button(2, Down).expect("botão");
    for _ in 0..20 {
        inject.move_by(128, -128).expect("arraste");
    }
    inject.button(2, Up).expect("botão");
    lab.expect(mark, "botao Right sobe");
    let seen = lab.since(mark);
    let count = |start: &str| seen.iter().filter(|l| l.starts_with(start)).count();
    assert_eq!(count("botao Left"), 4, "{seen:?}");
    assert_eq!(count("botao Right"), 2, "{seen:?}");
    let end = cursor();
    assert!(
        (end.0 - cx - 10.0).abs() < 0.1 && (end.1 - cy + 10.0).abs() < 0.1,
        "arraste foi de {cx},{cy} a {end:?}"
    );
    println!("ponteiro: posição absoluta, dois cliques e arraste de 20 meios pontos");

    let mark = lab.mark();
    inject.scroll(0, 120, ScrollUnit::Notch120).expect("roda");
    // Juntas, o sistema as entregaria somadas em um evento só.
    lab.expect(mark, "roda linhas");
    inject
        .scroll(5 * 256, -7 * 256, ScrollUnit::Subpixel)
        .expect("roda");
    lab.expect(mark, "roda pixels");
    println!("rolagem: {:?}", lab.since(mark));
    // Além da borda: o ponteiro fica no canto da tela.
    inject.move_by(100_000 * 256, 100_000 * 256).expect("canto");
    let corner = (
        f64::from(screen.x) + f64::from(screen.width),
        f64::from(screen.y) + f64::from(screen.height),
    );
    until("canto", || {
        let (x, y) = cursor();
        x < corner.0 && corner.0 - x <= 1.0 && y < corner.1 && corner.1 - y <= 1.0
    });
    inject
        .move_by(-600 * 256, -300 * 256)
        .expect("volta ao meio");
    println!("borda: o ponteiro para no último ponto da tela");
}

fn filho_segura(platform: Box<dyn Platform>) {
    let mut inject = injector(&*platform);
    for key in [SHIFT.0, A.0] {
        inject.key(key, Phase::Down, false).expect("tecla");
    }
    ready_to_die();
}

/// Teclas de um processo morto continuam pressionadas, e outro processo as solta.
fn presa(platform: Box<dyn Platform>) {
    let lab = Lab::open();
    let mark = lab.mark();
    let mut child = child("filho-segura");
    lab.expect(mark, "tecla KeyA desce");
    child.kill().expect("SIGKILL");
    child.wait().expect("fim do filho");
    sleep(Duration::from_secs(1));
    let held = pressed(A.1);
    println!("um segundo depois do SIGKILL, a tecla parece pressionada: {held:?} (sessão, física)");
    let mut inject = injector(&*platform);
    for key in [A.0, SHIFT.0] {
        inject.key(key, Phase::Up, false).expect("soltura");
    }
    lab.expect(mark, "tecla KeyA sobe");
    lab.expect(mark, "tecla ShiftLeft sobe");
    until("sessão limpa", || {
        pressed(A.1) == (false, false) && pressed(SHIFT.1) == (false, false)
    });
    println!("soltas por outro processo, e a janela viu as solturas");
}

/// Consome só F9, a tecla de parada deste ensaio.
#[derive(Default)]
pub struct Stop {
    pub keys: Mutex<Vec<(KeyUsage, Phase)>>,
    pub changed: Mutex<u32>,
}

impl LocalSink for Stop {
    fn key(&self, key: KeyUsage, phase: Phase) -> Verdict {
        self.keys.lock().unwrap().push((key, phase));
        if key == F9.0 {
            Verdict::Swallow
        } else {
            Verdict::Pass
        }
    }
    fn session_changed(&self) {
        *self.changed.lock().unwrap() += 1;
    }
}

/// Em quem recebe: a tecla de parada física é vista e consumida, e o que nós aplicamos não conta.
fn parada(platform: Box<dyn Platform>) {
    let hardware = Hardware::open();
    let lab = Lab::open();
    let mut inject = injector(&*platform);
    let mut watch = platform.local_watch().expect("observação");
    let sink = Arc::new(Stop::default());
    watch.start(Arc::clone(&sink) as _).expect("observação");
    let mark = lab.mark();
    lab.check_front();
    hardware.key(D.1, true);
    lab.expect(mark, "tecla KeyD desce");
    assert_eq!(
        inject.held_locally(D.0),
        Some(true),
        "não viu a tecla daqui"
    );
    hardware.key(D.1, false);
    hardware.tap(F9.1);
    for phase in [Phase::Down, Phase::Up] {
        inject.key(B.0, phase, false).expect("tecla");
    }
    lab.expect(mark, "tecla KeyB sobe");
    lab.expect(mark, "tecla KeyD sobe");
    let seen = lab.since(mark);
    assert!(!seen.iter().any(|l| l.contains("F9")), "{seen:?}");
    let keys = sink.keys.lock().unwrap().clone();
    assert_eq!(
        keys,
        [
            (D.0, Phase::Down),
            (D.0, Phase::Up),
            (F9.0, Phase::Down),
            (F9.0, Phase::Up)
        ]
    );
    println!("parada: F9 vista e consumida; a tecla aplicada não foi contada como daqui");

    // Um campo de senha em foco não encerra: digitar senhas faz parte do uso.
    EnableSecureEventInput();
    sleep(Duration::from_millis(500));
    assert_eq!(*sink.changed.lock().unwrap(), 0);
    let mark = lab.mark();
    for phase in [Phase::Down, Phase::Up] {
        inject.key(B.0, phase, false).expect("tecla");
    }
    lab.expect(mark, "tecla KeyB sobe");
    DisableSecureEventInput();
    println!("com entrada segura a observação continua e a aplicação chega à janela");
    watch.stop();
    let mark = lab.mark();
    hardware.tap(F9.1);
    lab.expect(mark, "tecla F9 sobe");
    assert_eq!(*sink.changed.lock().unwrap(), 0);
}
