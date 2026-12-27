//! Ensaios com entrada de verdade, no Windows em que rodam.
//!
//! Eles digitam, movem o ponteiro e trocam de janela, então só rodam sozinhos nas máquinas
//! descartáveis do GitHub. Em outra é preciso pedir, com `KKVM_ENSAIO_REAL=1`, e não usar o computador
//! enquanto isso. A entrada é sempre sintética: teclado e mouse físicos precisam de um ensaio com
//! alguém presente.

mod aplicacao;
mod captura;
mod fisico;
mod observacao;
mod processo;
mod sonda;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, RefCell};
use std::io::Write;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{JoinHandle, ThreadId, sleep, spawn};
use std::time::{Duration, Instant};

use kkvm_platform::{KeyUsage, Phase, ScrollUnit, Tap, TapState, Verdict};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardLayout, HKL, INPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE,
    LoadKeyboardLayoutW, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_XUP, UnloadKeyboardLayout,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, GetWindowRect,
    GetWindowThreadProcessId, MSG, PostMessageW, PostQuitMessage, RegisterClassExW, SetCursorPos,
    SetForegroundWindow, WM_CLOSE, WM_DESTROY, WM_INPUTLANGCHANGEREQUEST, WM_KEYDOWN, WM_KEYUP,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_XBUTTONDOWN,
    WM_XBUTTONUP, WNDCLASSEXW, WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

use super::sys;

/// Conta as alocações de cada thread, para provar que os ganchos não fazem nenhuma por evento.
struct Counting;

thread_local! {
    static ALLOCATIONS: Cell<u32> = const { Cell::new(0) };
}

#[global_allocator]
static COUNTING: Counting = Counting;

// SAFETY: repassa tudo ao alocador do sistema. A contagem não aloca nem tem destrutor.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.set(ALLOCATIONS.get().wrapping_add(1));
        // SAFETY: mesmo contrato de quem chamou.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: mesmo contrato de quem chamou.
        unsafe { System.dealloc(pointer, layout) }
    }
}

/// Marca que faz o papel do teclado físico onde o código distingue dedo de programa.
pub(super) const FINGER: usize = 0x0F1A_6E12;

/// Entrada de outro programa, que não se identifica.
const OTHER: usize = 0;

const A: KeyUsage = KeyUsage::keyboard(0x04);
const F8: KeyUsage = KeyUsage::keyboard(0x41);

/// Scan codes usados nos ensaios.
const SCAN_A: u16 = 0x1E;
const SCAN_B: u16 = 0x30;
const SCAN_F8: u16 = 0x42;
const SCAN_F13: u16 = 0x64;
const VK_A: usize = 0x41;
const VK_B: usize = 0x42;
const VK_F8: usize = 0x77;
const VK_F13: usize = 0x7C;

/// Escreve no registro do CI mesmo quando o ensaio passa. Só contagens e tempos.
fn report(line: std::fmt::Arguments<'_>) {
    let _ = writeln!(std::io::stdout().lock(), "medida: {line}");
}

fn is_allowed() -> bool {
    is_disposable() || std::env::var_os("KKVM_ENSAIO_REAL").is_some()
}

/// Máquina que o GitHub cria para um job e apaga depois. Um executor próprio também define
/// `GITHUB_ACTIONS`, mas pode ser o computador de alguém. Só na descartável um ensaio carrega outro
/// layout de teclado ou troca a área de trabalho.
fn is_disposable() -> bool {
    std::env::var_os("RUNNER_ENVIRONMENT").is_some_and(|kind| kind == "github-hosted")
}

/// Prazo de um ensaio. Vencido, o processo inteiro termina, e os ganchos vão junto.
struct Limit(Arc<AtomicBool>);

impl Limit {
    fn start() -> Self {
        let over = Arc::new(AtomicBool::new(false));
        spawn({
            let over = Arc::clone(&over);
            move || {
                let limit = Instant::now() + Duration::from_secs(90);
                while !over.load(Ordering::Acquire) {
                    if Instant::now() > limit {
                        report(format_args!("ensaio interrompido pelo prazo"));
                        std::process::exit(3);
                    }
                    sleep(Duration::from_millis(100));
                }
            }
        });
        Self(over)
    }
}

impl Drop for Limit {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// Palco de um ensaio: um por vez, com prazo, uma janela própria na frente e nada pressionado antes
/// nem depois.
struct Stage {
    witness: Witness,
    _limit: Limit,
    _turn: MutexGuard<'static, ()>,
}

/// Um ensaio por vez: todos usam o mesmo teclado e o mesmo mouse.
static TURN: Mutex<()> = Mutex::new(());

fn stage() -> Option<Stage> {
    if !is_allowed() {
        println!("pulado: usa teclado e mouse. Peça com KKVM_ENSAIO_REAL=1 em uma máquina livre.");
        return None;
    }
    let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let limit = Limit::start();
    see_real_pixels();
    lift_everything();
    let witness = Witness::open(200, 600);
    witness.show();
    Some(Stage {
        witness,
        _limit: limit,
        _turn: turn,
    })
}

fn see_real_pixels() {
    // SAFETY: só muda este processo.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

impl Drop for Stage {
    fn drop(&mut self) {
        lift_everything();
    }
}

fn pressed() -> Vec<u32> {
    (0x01..=0xFE).filter(|vk| sys::is_down(*vk)).collect()
}

fn lift_everything() {
    for vk in pressed() {
        let button = |flags, data| sys::mouse_input(0, 0, data, flags, OTHER);
        sys::send(&[match vk {
            0x01 => button(MOUSEEVENTF_LEFTUP, 0),
            0x02 => button(MOUSEEVENTF_RIGHTUP, 0),
            0x04 => button(MOUSEEVENTF_MIDDLEUP, 0),
            0x05 => button(MOUSEEVENTF_XUP, 1),
            0x06 => button(MOUSEEVENTF_XUP, 2),
            vk => sys::key_input(vk as u16, 0, KEYEVENTF_KEYUP, OTHER),
        }]);
    }
}

/// Espera uma condição, com prazo folgado: o ensaio não depende de quando a máquina atende.
#[track_caller]
fn eventually(what: &str, mut condition: impl FnMut() -> bool) -> Duration {
    let started = Instant::now();
    while !condition() {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "não aconteceu: {what}"
        );
        sleep(Duration::from_millis(1));
    }
    started.elapsed()
}

fn key(scan: u16, extended: bool, down: bool, mark: usize) -> INPUT {
    let mut flags = KEYEVENTF_SCANCODE;
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if !down {
        flags |= KEYEVENTF_KEYUP;
    }
    sys::key_input(0, scan, flags, mark)
}

fn down(scan: u16) {
    assert_eq!(sys::send(&[key(scan, false, true, OTHER)]), 1);
}

fn up(scan: u16) {
    assert_eq!(sys::send(&[key(scan, false, false, OTHER)]), 1);
}

/// Desce e sobe uma tecla, como outro programa faria.
fn strike(scan: u16, extended: bool) {
    for phase in [true, false] {
        assert_eq!(sys::send(&[key(scan, extended, phase, OTHER)]), 1);
    }
}

fn nudge(dx: i32, dy: i32) {
    let input = sys::mouse_input(dx, dy, 0, MOUSEEVENTF_MOVE, OTHER);
    assert_eq!(sys::send(&[input]), 1);
}

/// Leva o ponteiro a um pixel. Em uma máquina lenta, a primeira tentativa já ficou sem efeito.
#[track_caller]
fn put_cursor(x: i32, y: i32) {
    let mut tries = 0;
    eventually("ponteiro no lugar", || {
        tries += 1;
        // SAFETY: só move o ponteiro.
        unsafe { SetCursorPos(x, y) };
        sys::cursor() == Some((x, y))
    });
    if tries > 1 {
        report(format_args!("ponteiro no lugar só na tentativa {tries}"));
    }
}

/// Traz uma janela para a frente. O Windows só obedece a quem recebeu a última entrada, e uma tecla
/// nula basta para isso.
fn bring_to_front(window: HWND) {
    eventually("janela na frente", || {
        sys::send(&[
            sys::key_input(0, 0, 0, OTHER),
            sys::key_input(0, 0, KEYEVENTF_KEYUP, OTHER),
        ]);
        // SAFETY: uma janela que não existe só produz erro.
        unsafe { SetForegroundWindow(window) };
        sleep(Duration::from_millis(20));
        sys::foreground() == window
    });
}

/// Layout ABNT2 em uma janela, enquanto este valor existir.
struct Abnt2 {
    window: HWND,
    before: HKL,
    layout: HKL,
}

impl Abnt2 {
    fn on(window: HWND) -> Self {
        // SAFETY: carrega um layout do próprio sistema, por um nome estático.
        let layout = unsafe { LoadKeyboardLayoutW(windows_sys::w!("00010416"), 0) };
        assert!(!layout.is_null(), "layout ABNT2 instalado");
        let this = Self {
            window,
            before: layout_of(window),
            layout,
        };
        this.set(layout);
        this
    }

    fn set(&self, layout: HKL) {
        eventually("troca de layout", || {
            // SAFETY: pede a troca com uma mensagem comum.
            unsafe {
                PostMessageW(self.window, WM_INPUTLANGCHANGEREQUEST, 0, layout as LPARAM);
            }
            sleep(Duration::from_millis(20));
            layout_of(self.window) == layout
        });
    }
}

impl Drop for Abnt2 {
    fn drop(&mut self) {
        // As janelas seguintes herdam o layout em uso.
        self.set(self.before);
        // SAFETY: foi carregado em `on`.
        unsafe { UnloadKeyboardLayout(self.layout) };
    }
}

fn layout_of(window: HWND) -> HKL {
    // SAFETY: só consulta.
    unsafe { GetKeyboardLayout(GetWindowThreadProcessId(window, null_mut())) }
}

type Messages = Arc<Mutex<Vec<(u32, usize)>>>;

thread_local! {
    static SEEN: RefCell<Option<Messages>> = const { RefCell::new(None) };
    /// Se o ponteiro já passou pela janela desta thread.
    static TOUCHED: RefCell<Arc<AtomicBool>> = RefCell::default();
}

/// Janela comum que anota as teclas, os cliques e a rolagem que recebe: o papel dos aplicativos.
struct Witness {
    window: isize,
    seen: Messages,
    touched: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Witness {
    /// Cria a janela, com esta posição e largura, sem trazê-la para a frente.
    fn open(left: i32, width: i32) -> Self {
        let seen = Messages::default();
        let touched = Arc::new(AtomicBool::new(false));
        let (ready, window) = channel();
        let thread = spawn({
            let (seen, touched) = (Arc::clone(&seen), Arc::clone(&touched));
            move || {
                SEEN.set(Some(seen));
                TOUCHED.set(touched);
                let name = windows_sys::w!("kkvm-testemunha");
                // SAFETY: classe e janela usam um procedimento deste executável e um nome estático.
                let window = unsafe {
                    let module = GetModuleHandleW(null());
                    RegisterClassExW(&WNDCLASSEXW {
                        cbSize: size_of::<WNDCLASSEXW>() as u32,
                        lpfnWndProc: Some(on_witness),
                        hInstance: module,
                        lpszClassName: name,
                        ..Default::default()
                    });
                    CreateWindowExW(
                        WS_EX_TOPMOST,
                        name,
                        name,
                        WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                        left,
                        150,
                        width,
                        450,
                        null_mut(),
                        null_mut(),
                        module,
                        null(),
                    )
                };
                ready.send(window as isize).unwrap();
                let mut message = MSG::default();
                // SAFETY: laço de mensagens desta thread.
                unsafe {
                    while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                        DispatchMessageW(&message);
                    }
                }
            }
        });
        let window = window.recv().unwrap();
        assert_ne!(window, 0, "janela criada");
        Self {
            window,
            seen,
            touched,
            thread: Some(thread),
        }
    }

    /// Traz para a frente, com o ponteiro em cima e a lista vazia.
    fn show(&self) {
        bring_to_front(self.window as HWND);
        let mut area = RECT::default();
        // SAFETY: `area` é válida para escrita.
        unsafe { GetWindowRect(self.window as HWND, &mut area) };
        let (x, y) = ((area.left + area.right) / 2, (area.top + area.bottom) / 2);
        // Por um instante o mouse ainda pode valer para a janela que acabou de sair dali.
        self.touched.store(false, Ordering::Release);
        eventually("mouse na janela", || {
            nudge(1, 0);
            put_cursor(x, y);
            self.touched.load(Ordering::Acquire)
        });
        self.take();
    }

    /// O que chegou desde a última consulta.
    fn take(&self) -> Vec<(u32, usize)> {
        std::mem::take(&mut *self.seen.lock().unwrap())
    }

    /// O que chegou desde a última consulta tem de ser exatamente isto. Uma tecla a mais, digitada
    /// agora, prova que a janela estava ouvindo e que nada ficou para trás dela.
    #[track_caller]
    fn expect(&self, messages: &[(u32, usize)]) {
        strike(SCAN_F13, false);
        let mut expected = messages.to_vec();
        expected.extend([(WM_KEYDOWN, VK_F13), (WM_KEYUP, VK_F13)]);
        eventually("fim do que a janela recebeu", || {
            self.seen.lock().unwrap().last() == Some(&(WM_KEYUP, VK_F13))
        });
        assert_eq!(self.take(), expected);
    }

    /// Espera uma mensagem chegar, sem consumir nada.
    #[track_caller]
    fn wait_for(&self, message: (u32, usize)) -> Duration {
        eventually("mensagem na janela", || {
            self.seen.lock().unwrap().contains(&message)
        })
    }
}

impl Drop for Witness {
    fn drop(&mut self) {
        // SAFETY: fechar é uma mensagem comum.
        unsafe { PostMessageW(self.window as HWND, WM_CLOSE, 0, 0) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

unsafe extern "system" fn on_witness(
    window: HWND,
    message: u32,
    value: WPARAM,
    data: LPARAM,
) -> LRESULT {
    let note = |value| {
        SEEN.with_borrow(|seen| {
            if let Some(seen) = seen {
                seen.lock().unwrap().push((message, value));
            }
        });
    };
    match message {
        // Uma tecla nula é só o que traz a janela para a frente.
        WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP => {
            if value != 0 {
                note(value);
            }
            // Sem o menu que Alt e F10 abririam.
            return 0;
        }
        // Na parte alta: qual botão lateral, ou quanto rolou. Na baixa, o que está pressionado.
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN
        | WM_MBUTTONUP | WM_XBUTTONDOWN | WM_XBUTTONUP | WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            note(value >> 16 & 0xFFFF);
            return 0;
        }
        WM_MOUSEMOVE => TOUCHED.with_borrow(|touched| touched.store(true, Ordering::Release)),
        // SAFETY: a janela é desta thread.
        WM_CLOSE => unsafe {
            DestroyWindow(window);
        },
        // SAFETY: encerra o laço desta thread.
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        _ => {}
    }
    // SAFETY: repassa os argumentos recebidos.
    unsafe { DefWindowProcW(window, message, value, data) }
}

/// O que o destino da captura recebeu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Got {
    Key(KeyUsage, Phase, Option<bool>),
    Button(u8, Phase),
    Motion(i32, i32),
    Scroll(i32, i32),
    Unmapped,
    State(TapState),
}

/// Destino que anota tudo, com o instante de cada chamada.
struct Recorder {
    got: Mutex<Vec<(Instant, Got)>>,
    swallow: AtomicBool,
    /// Demora da próxima resposta, em milissegundos.
    nap: AtomicU64,
    /// Quem chamou, e quantas alocações essa thread já tinha feito.
    caller: Mutex<Vec<(ThreadId, u32)>>,
}

impl Recorder {
    fn new(swallow: bool) -> Arc<Self> {
        Arc::new(Self {
            got: Mutex::new(Vec::with_capacity(8_192)),
            swallow: AtomicBool::new(swallow),
            nap: AtomicU64::new(0),
            caller: Mutex::new(Vec::with_capacity(8)),
        })
    }

    fn note(&self, got: Got) -> Verdict {
        self.got.lock().unwrap().push((Instant::now(), got));
        let here = std::thread::current().id();
        let mut caller = self.caller.lock().unwrap();
        match caller.iter_mut().find(|(thread, _)| *thread == here) {
            Some((_, allocations)) => *allocations = ALLOCATIONS.get(),
            None => caller.push((here, ALLOCATIONS.get())),
        }
        drop(caller);
        let nap = self.nap.swap(0, Ordering::Relaxed);
        if nap > 0 {
            sleep(Duration::from_millis(nap));
        }
        if self.swallow.load(Ordering::Relaxed) {
            Verdict::Swallow
        } else {
            Verdict::Pass
        }
    }

    fn take(&self) -> Vec<Got> {
        let mut got = self.got.lock().unwrap();
        got.drain(..).map(|(_, got)| got).collect()
    }

    /// Alocações da thread dos ganchos até a última chamada. Falha se houve mais de uma thread.
    fn allocations(&self) -> u32 {
        let caller = self.caller.lock().unwrap();
        assert_eq!(caller.len(), 1, "uma thread só");
        caller[0].1
    }

    fn has(&self, wanted: Got) -> bool {
        self.got
            .lock()
            .unwrap()
            .iter()
            .any(|(_, got)| *got == wanted)
    }
}

impl Tap for Recorder {
    fn key(&self, key: KeyUsage, phase: Phase, repeat: Option<bool>) -> Verdict {
        self.note(Got::Key(key, phase, repeat))
    }
    fn button(&self, button: u8, phase: Phase) -> Verdict {
        self.note(Got::Button(button, phase))
    }
    fn motion(&self, dx: i32, dy: i32) -> Verdict {
        self.note(Got::Motion(dx, dy))
    }
    fn scroll(&self, dx: i32, dy: i32, unit: ScrollUnit) -> Verdict {
        assert_eq!(unit, ScrollUnit::Notch120);
        self.note(Got::Scroll(dx, dy))
    }
    fn unmapped(&self) -> Verdict {
        self.note(Got::Unmapped)
    }
    fn state(&self, state: TapState) {
        self.note(Got::State(state));
    }
}

/// Repete `act` em um ritmo fixo.
fn paced(count: u32, per_second: u32, mut act: impl FnMut(u32)) {
    let started = Instant::now();
    for index in 0..count {
        act(index);
        let next = started + Duration::from_secs(1) * (index + 1) / per_second;
        while Instant::now() < next {
            std::hint::spin_loop();
        }
    }
}

/// Mediana, percentil 99 e máximo, em microssegundos.
fn percentiles(mut times: Vec<Duration>) -> String {
    times.sort_unstable();
    let at = |part: usize| times[(times.len() - 1) * part / 100].as_micros();
    format!("p50={}us p99={}us máx={}us", at(50), at(99), at(100))
}
