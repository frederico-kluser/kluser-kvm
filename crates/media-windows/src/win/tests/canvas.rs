//! Janela que mostra a cena, no papel do que a pessoa escolheria.

use std::cell::Cell;
use std::sync::atomic::AtomicU32;
use std::sync::mpsc::channel;
use std::thread::JoinHandle;

use kkvm_media::Area;
use windows::Graphics::Capture::GraphicsCaptureItem;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateCompatibleBitmap, CreateCompatibleDC, CreateSolidBrush, DeleteObject,
    EndPaint, FillRect, GdiFlush, GetDC, HDC, InvalidateRect, MONITOR_DEFAULTTOPRIMARY,
    MonitorFromPoint, PAINTSTRUCT, ReleaseDC, SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_KEYBOARD, KEYEVENTF_KEYUP, SendInput,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW, GWL_EXSTYLE,
    GetClientRect, GetCursorPos, GetForegroundWindow, GetMessageW, GetWindowLongPtrW,
    GetWindowThreadProcessId, MSG, PostMessageW, PostQuitMessage, RegisterClassW, SHOW_WINDOW_CMD,
    SWP_NOACTIVATE, SWP_NOZORDER, SendMessageW, SetCursorPos, SetForegroundWindow,
    SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, ShowWindow, ULW_OPAQUE,
    UpdateLayeredWindow, WDA_MONITOR, WM_APP, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_PAINT,
    WM_SIZE, WNDCLASSW, WS_EX_LAYERED, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};
use windows::core::{HSTRING, factory, w};

use super::*;

/// Mostra a cena com o número que vem junto.
const SHOW: u32 = WM_APP;
/// Pede para não aparecer em capturas.
const PROTECT: u32 = WM_APP + 1;
/// Passa a pintar também o que não cabe na tela.
const WHOLE: u32 = WM_APP + 2;
/// Só a thread dona da janela muda a visibilidade dela.
const CHANGE: u32 = WM_APP + 3;
/// Colunas e linhas da cena.
const GRID: Size = (16, 9);

pub struct Canvas {
    window: isize,
    thread: Option<JoinHandle<()>>,
}

impl Canvas {
    pub fn open(title: &str, place: Area) -> Self {
        let (ready, window) = channel();
        let title = HSTRING::from(title);
        let thread = spawn(move || {
            crate::win::know_dpi();
            let class = w!("kkvm-ensaio-da-imagem");
            // SAFETY: a classe e a janela usam um procedimento deste executável e textos que vivem até o fim das
            // chamadas. O laço é o desta thread.
            unsafe {
                let module = GetModuleHandleW(None).expect("módulo").into();
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(procedure),
                    hInstance: module,
                    lpszClassName: class,
                    ..Default::default()
                });
                let window = CreateWindowExW(
                    WS_EX_TOPMOST,
                    class,
                    &title,
                    WS_POPUP | WS_VISIBLE,
                    place.x,
                    place.y,
                    place.width as i32,
                    place.height as i32,
                    None,
                    None,
                    Some(module),
                    None,
                )
                .expect("janela");
                ready.send(window.0 as isize).expect("ensaio");
                let mut message = MSG::default();
                while GetMessageW(&mut message, None, 0, 0).as_bool() {
                    DispatchMessageW(&message);
                }
            }
        });
        Self {
            window: window.recv().expect("janela"),
            thread: Some(thread),
        }
    }

    pub fn window(&self) -> HWND {
        HWND(self.window as *mut _)
    }

    /// Mostra a cena `number`, já desenhada quando volta.
    pub fn show(&self, number: u32) {
        // SAFETY: a janela pinta na thread dela, e o número vai por valor.
        unsafe { SendMessageW(self.window(), SHOW, Some(WPARAM(number as usize)), None) };
    }

    /// Espera o que já foi pintado aparecer na tela.
    pub fn settle() {
        for _ in 0..2 {
            // SAFETY: só espera a próxima imagem.
            unsafe { DwmFlush() }.expect("composição");
        }
    }

    pub fn place(&self, place: Area) {
        // SAFETY: só muda a nossa janela.
        unsafe {
            SetWindowPos(
                self.window(),
                None,
                place.x,
                place.y,
                place.width as i32,
                place.height as i32,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        }
        .expect("lugar");
    }

    /// Minimiza, esconde ou mostra outra vez.
    pub fn change(&self, how: SHOW_WINDOW_CMD) {
        // SAFETY: o pedido é só um valor. A dona atende na mesma ordem que os desenhos.
        unsafe { SendMessageW(self.window(), CHANGE, Some(WPARAM(how.0 as usize)), None) };
    }

    /// Traz para a frente. O Windows só obedece a quem recebeu a última entrada, e uma tecla nula basta para isso.
    pub fn come_forward(&self) {
        eventually("janela na frente", || {
            let mut key = INPUT {
                r#type: INPUT_KEYBOARD,
                ..Default::default()
            };
            // SAFETY: a tecla nula não digita nada, e uma janela que não existe só produz erro.
            unsafe {
                SendInput(&[key], size_of::<INPUT>() as i32);
                key.Anonymous.ki.dwFlags = KEYEVENTF_KEYUP;
                SendInput(&[key], size_of::<INPUT>() as i32);
                let _ = SetForegroundWindow(self.window());
            }
            sleep(Duration::from_millis(20));
            // Um seletor já pedido toma a frente em seguida, e tomá-la de volta o fecharia.
            is_ours_in_front()
        });
    }

    pub fn is_in_front(&self) -> bool {
        // SAFETY: só pergunta.
        unsafe { GetForegroundWindow() == self.window() }
    }

    /// Deixa outro programa na frente: a barra de tarefas, que está sempre lá.
    pub fn leave_front(&self) {
        eventually("outro programa na frente", || {
            // SAFETY: só procura a janela e pede a troca.
            unsafe {
                if let Ok(bar) = FindWindowW(w!("Shell_TrayWnd"), None) {
                    let _ = SetForegroundWindow(bar);
                }
            }
            sleep(Duration::from_millis(20));
            !is_ours_in_front()
        });
    }

    /// Pede ao sistema que ela não apareça em capturas.
    pub fn protect(&self) {
        // SAFETY: só o próprio programa pode pedir, e a mensagem é atendida na thread da janela.
        unsafe { SendMessageW(self.window(), PROTECT, None, None) };
    }

    /// Pinta também o que passa da tela, que o Windows recorta da pintura comum. Depois disto ela não muda mais de
    /// tamanho.
    pub fn paint_beyond_screen(&self) {
        // SAFETY: a mensagem é atendida na thread da janela.
        unsafe { SendMessageW(self.window(), WHOLE, None, None) };
    }

    /// Como o seletor a entregaria, sem ele.
    pub fn item(&self) -> GraphicsCaptureItem {
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>();
        let interop = interop.expect("captura");
        // Espere a composição da janela antes da primeira consulta. Se o serviço não
        // responder, informe a categoria do erro, sem o nome ou o identificador da janela.
        Self::settle();
        let start = Instant::now();
        loop {
            // SAFETY: a janela é nossa e está viva.
            match unsafe { interop.CreateForWindow(self.window()) } {
                Ok(item) => return item,
                Err(error) if start.elapsed() >= Duration::from_secs(10) => {
                    panic!("a captura recusou a janela de ensaio ({:?})", error.code());
                }
                Err(_) => sleep(Duration::from_millis(20)),
            }
        }
    }

    /// Mostra uma cena nova a cada imagem que o Windows monta, até o que volta ser descartado.
    pub fn animate(self: &Arc<Self>) -> Animation {
        let shown = Arc::new(AtomicU32::new(0));
        let over = Arc::new(AtomicBool::new(false));
        let thread = spawn({
            let (canvas, shown, over) = (Arc::clone(self), Arc::clone(&shown), Arc::clone(&over));
            move || {
                while !over.load(Ordering::Acquire) {
                    canvas.show(shown.fetch_add(1, Ordering::AcqRel) + 1);
                    // SAFETY: só espera a próxima imagem.
                    unsafe { DwmFlush() }.expect("composição");
                }
            }
        });
        Animation {
            shown,
            over,
            thread: Some(thread),
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: fechar é uma mensagem comum.
        let _ = unsafe { PostMessageW(Some(self.window()), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Se a janela da frente é deste programa.
fn is_ours_in_front() -> bool {
    let mut process = 0;
    // SAFETY: só pergunta.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut process)) };
    process == std::process::id()
}

pub struct Animation {
    shown: Arc<AtomicU32>,
    over: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Animation {
    /// O número pintado por último.
    pub fn shown(&self) -> u32 {
        self.shown.load(Ordering::Acquire)
    }
}

impl Drop for Animation {
    fn drop(&mut self) {
        self.over.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// O monitor principal e o lugar dele, sem o seletor.
pub fn monitor() -> (GraphicsCaptureItem, Area) {
    let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>();
    // SAFETY: só consulta o monitor, que está vivo.
    let item = unsafe {
        let handle = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        interop.expect("captura").CreateForMonitor(handle)
    };
    let main = crate::win::monitors::list()
        .into_iter()
        .find(|monitor| (monitor.area.x, monitor.area.y) == (0, 0));
    (item.expect("monitor"), main.expect("principal").area)
}

/// O ponteiro em um lugar da tela, até isto ser descartado.
pub struct Pointer(POINT);

impl Pointer {
    pub fn at(x: i32, y: i32) -> Self {
        let mut before = POINT::default();
        // SAFETY: a chamada só escreve o lugar.
        unsafe { GetCursorPos(&mut before) }.expect("ponteiro");
        Self::put(x, y);
        Self(before)
    }

    /// Logo depois de um movimento, `SetCursorPos` às vezes só vale mais tarde.
    pub fn put(x: i32, y: i32) {
        eventually("ponteiro no lugar", || {
            let mut now = POINT::default();
            // SAFETY: só move o ponteiro e pergunta onde ele está.
            unsafe {
                let _ = SetCursorPos(x, y);
                let _ = GetCursorPos(&mut now);
            }
            (now.x, now.y) == (x, y)
        });
    }
}

impl Drop for Pointer {
    fn drop(&mut self) {
        Self::put(self.0.x, self.0.y);
    }
}

thread_local! {
    // O primeiro SHOW pode chegar antes de WM_PAINT. Ainda não há uma
    // cena anterior cujos quadrados iguais possam ser reaproveitados.
    static NUMBER: Cell<Option<u32>> = const { Cell::new(None) };
    /// Onde se pinta depois de [`WHOLE`]. Só as medidas o usam, e ele fica até o programa acabar.
    static MEMORY: Cell<Option<HDC>> = const { Cell::new(None) };
}

/// Prepara um lugar na memória do tamanho da janela, que o sistema passa a mostrar inteiro.
fn paint_in_memory(window: HWND) {
    let size = whole(window);
    // SAFETY: a janela é desta thread, e o lugar é criado aqui.
    unsafe {
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, size.cx, size.cy);
        SelectObject(memory, bitmap.into());
        ReleaseDC(None, screen);
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE) | WS_EX_LAYERED.0 as isize;
        SetWindowLongPtrW(window, GWL_EXSTYLE, style);
        MEMORY.set(Some(memory));
        paint(window, memory, None, NUMBER.get().unwrap_or_default());
        present(window, memory);
    }
}

/// Mostra o que foi pintado na memória.
fn present(window: HWND, memory: HDC) {
    let size = whole(window);
    // SAFETY: a janela é desta thread, e a memória tem o tamanho dela.
    unsafe {
        UpdateLayeredWindow(
            window,
            None,
            None,
            Some(&size),
            Some(memory),
            Some(&POINT::default()),
            COLORREF(0),
            None,
            ULW_OPAQUE,
        )
    }
    .expect("janela inteira");
}

fn whole(window: HWND) -> SIZE {
    let mut area = RECT::default();
    // SAFETY: a janela é desta thread, e `area` é válida para escrita.
    let _ = unsafe { GetClientRect(window, &mut area) };
    SIZE {
        cx: area.right,
        cy: area.bottom,
    }
}

/// Pinta os quadrados da cena que mudam entre dois números, ou todos.
fn paint(window: HWND, to: HDC, before: Option<u32>, number: u32) {
    let size = whole(window);
    let size = (size.cx as u32, size.cy as u32);
    for (column, row) in (0..GRID.0).flat_map(|c| (0..GRID.1).map(move |r| (c, r))) {
        // Os mesmos limites de `scene::pixel`.
        let edge = |n: u32, side: u32, count: u32| (n * side).div_ceil(count);
        let (left, right) = (
            edge(column, size.0, GRID.0),
            edge(column + 1, size.0, GRID.0),
        );
        let (top, bottom) = (edge(row, size.1, GRID.1), edge(row + 1, size.1, GRID.1));
        if left == right || top == bottom {
            continue;
        }
        let color = |number| scene::pixel(left, top, size, number);
        let new = color(number);
        if before.is_some_and(|before| color(before) == new) {
            continue;
        }
        let [r, g, b] = new.map(u32::from);
        let place = RECT {
            left: left as i32,
            top: top as i32,
            right: right as i32,
            bottom: bottom as i32,
        };
        // SAFETY: o pincel é criado e apagado aqui, e o destino vale até quem chamou devolvê-lo.
        unsafe {
            let brush = CreateSolidBrush(COLORREF(r | g << 8 | b << 16));
            FillRect(to, &place, brush);
            let _ = DeleteObject(brush.into());
        }
    }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    first: WPARAM,
    second: LPARAM,
) -> LRESULT {
    match message {
        SHOW => {
            let number = first.0 as u32;
            let before = NUMBER.replace(Some(number));
            if let Some(memory) = MEMORY.get() {
                paint(window, memory, before, number);
                present(window, memory);
                return LRESULT(0);
            }
            // SAFETY: a janela é desta thread, e o destino é devolvido logo depois.
            unsafe {
                let to = GetDC(Some(window));
                paint(window, to, before, number);
                ReleaseDC(Some(window), to);
                let _ = GdiFlush();
            }
        }
        CHANGE => {
            // SAFETY: a janela pertence a esta thread.
            let _ = unsafe { ShowWindow(window, SHOW_WINDOW_CMD(first.0 as i32)) };
        }
        WHOLE => paint_in_memory(window),
        // SAFETY: a janela é desta thread.
        PROTECT => unsafe { SetWindowDisplayAffinity(window, WDA_MONITOR) }.expect("proteção"),
        WM_PAINT => {
            let mut about = PAINTSTRUCT::default();
            // SAFETY: a janela é desta thread, e a pintura começa e acaba aqui.
            unsafe {
                let to = BeginPaint(window, &mut about);
                paint(window, to, None, NUMBER.get().unwrap_or_default());
                let _ = EndPaint(window, &about);
            }
        }
        // Tudo é pintado de novo: sem fundo, a janela nunca pisca.
        WM_ERASEBKGND => return LRESULT(1),
        // SAFETY: só pede outra pintura.
        WM_SIZE => unsafe {
            let _ = InvalidateRect(Some(window), None, false);
        },
        // SAFETY: a janela é desta thread.
        WM_CLOSE => unsafe {
            let _ = DestroyWindow(window);
        },
        // SAFETY: encerra o laço desta thread.
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        // SAFETY: repassa ao sistema o que ele mandou.
        _ => return unsafe { DefWindowProcW(window, message, first, second) },
    }
    LRESULT(0)
}
