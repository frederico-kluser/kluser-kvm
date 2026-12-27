//! Thread que hospeda os ganchos e os avisos da sessão.
//!
//! O Windows chama um gancho na thread que o instalou, e só enquanto ela atende mensagens. Por isso
//! ela não faz mais nada: tem prioridade alta e não espera por ninguém. Se o processo morrer, por
//! qualquer motivo, os ganchos somem com ele.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr::null_mut;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use kkvm_platform::{DeviceError, Verdict};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Power::{
    HPOWERNOTIFY, RegisterSuspendResumeNotification, UnregisterSuspendResumeNotification,
};
use windows_sys::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    KEYEVENTF_KEYUP, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
};
use windows_sys::Win32::UI::Input::{
    RAWINPUTDEVICE, RIDEV_INPUTSINK, RIDEV_REMOVE, RegisterRawInputDevices,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DEVICE_NOTIFY_WINDOW_HANDLE, DefWindowProcW, DestroyWindow,
    DispatchMessageW, EVENT_SYSTEM_DESKTOPSWITCH, EVENT_SYSTEM_FOREGROUND, GetMessageTime,
    GetMessageW, HC_ACTION, HOOKPROC, HWND_MESSAGE, KBDLLHOOKSTRUCT, LLKHF_EXTENDED,
    LLKHF_INJECTED, LLKHF_UP, MSG, MSLLHOOKSTRUCT, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND,
    PBT_APMSUSPEND, PostMessageW, PostQuitMessage, RegisterClassExW, SetTimer, SetWindowsHookExW,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WINEVENT_OUTOFCONTEXT, WM_APP, WM_HOTKEY,
    WM_INPUT, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_POWERBROADCAST, WM_RBUTTONDOWN, WM_TIMER,
    WM_WTSSESSION_CHANGE, WM_XBUTTONDOWN, WNDCLASSEXW, WTS_CONSOLE_DISCONNECT,
    WTS_REMOTE_DISCONNECT, WTS_SESSION_LOCK, WTS_SESSION_LOGOFF,
};

use super::sys;
use crate::keys::{Seen, resolve, scan_from_vk};
use crate::watch::{BEAT, Watch, is_late};

/// Tecla do gancho de teclado.
pub struct KeyEvent {
    vk: u32,
    scan: u32,
    extended: bool,
    /// Desceu, e não subiu.
    pub down: bool,
    /// Veio de um programa, e não do teclado.
    pub injected: bool,
    /// Instante em [`sys::clock`].
    pub time: u32,
    /// Marca de quem aplicou, ou zero.
    pub mark: usize,
}

impl KeyEvent {
    pub fn vk(&self) -> u32 {
        self.vk
    }

    /// O que a tecla representa.
    pub fn seen(&self) -> Seen {
        // Alguns programas aplicam só o código virtual.
        let (scan, extended) = match self.scan {
            0 => scan_from_vk(self.vk, sys::scan_of(self.vk)),
            scan => (scan, self.extended),
        };
        resolve(self.vk, scan, extended)
    }
}

/// Evento do gancho de mouse.
pub struct MouseEvent {
    /// Mensagem `WM_*` correspondente.
    pub message: u32,
    /// Onde o ponteiro estaria. Não é limitado às bordas.
    pub at: (i32, i32),
    /// Botão lateral ou rolagem, conforme a mensagem.
    pub data: i16,
    /// Instante em [`sys::clock`].
    pub time: u32,
    /// Marca de quem aplicou, ou zero.
    pub mark: usize,
}

/// Quem usa a thread. Tudo é chamado nela.
pub trait Handler {
    /// Tecla.
    fn keyboard(&self, event: &KeyEvent) -> Verdict;
    /// Mouse.
    fn mouse(&self, event: &MouseEvent) -> Verdict {
        let _ = event;
        Verdict::Pass
    }
    /// O dispositivo que se moveu informa posição, e não deslocamento.
    fn device(&self, absolute: bool) {
        let _ = absolute;
    }
    /// A tecla reservada chegou pelo segundo caminho. Devolve se o gancho deixou de vê-la.
    fn hotkey(&self, time: u32) -> bool {
        let _ = time;
        false
    }
    /// Tudo instalado e conferido.
    fn ready(&self) {}
    /// A última resposta demorou tanto que o sistema pode ter entregado o evento. `press` diz se ele
    /// era uma descida.
    fn late(&self, press: bool);
    /// Cobertura perdida. Acontece no máximo uma vez, e nada é reinstalado.
    fn lost(&self, reason: DeviceError);
    /// Se ainda falta consumir a soltura de algo que os aplicativos não viram descer.
    fn busy(&self) -> bool;
}

/// O que instalar além do teclado.
pub struct Options {
    /// Gancho de mouse.
    pub mouse: bool,
    /// Código virtual da tecla que ganha o segundo caminho.
    pub hotkey: Option<u32>,
}

/// Número de cada gancho nas contagens.
pub const KEYBOARD: usize = 0;
pub const MOUSE: usize = 1;

/// Tecla sem significado em layout nenhum. Só a soltura dela é aplicada.
const VK_PROBE: u16 = 0xE8;

/// Pedidos feitos à thread.
const RELEASE: u32 = WM_APP;
const LEAVE: u32 = WM_APP + 1;
#[cfg(test)]
const STALL: u32 = WM_APP + 2;

/// Tempo para começar, e para terminar depois do prazo da cauda.
const PATIENCE: Duration = Duration::from_secs(2);

/// Atraso da próxima thread antes de fazer qualquer coisa, em milissegundos.
#[cfg(test)]
pub static LATE: AtomicU32 = AtomicU32::new(0);

/// O que as outras threads alcançam.
#[derive(Default)]
struct Shared {
    hooks: [AtomicPtr<c_void>; 2],
    window: AtomicPtr<c_void>,
    /// Conferências que voltaram por um gancho.
    echoes: AtomicU32,
}

impl Shared {
    /// Remove um gancho. Vale de qualquer thread, e a segunda vez não faz nada.
    fn unhook(&self, which: usize) {
        let handle = self.hooks[which].swap(null_mut(), Ordering::AcqRel);
        if !handle.is_null() {
            // SAFETY: o identificador veio de `SetWindowsHookExW`, e a troca acima garante que só um
            // lado o usa.
            unsafe { UnhookWindowsHookEx(handle) };
        }
    }

    fn post(&self, message: u32, value: usize) {
        let window = self.window.load(Ordering::Acquire);
        // Com janela nula, a mensagem iria para a thread de quem chamou.
        if !window.is_null() {
            // SAFETY: a janela é deste processo. Se ela acabou de fechar, a chamada só devolve erro.
            unsafe { PostMessageW(window, message, value, 0) };
        }
    }
}

/// Thread em funcionamento. Quem a cria precisa encerrá-la.
pub struct Pump {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Pump {
    /// Instala os ganchos e confere que eles recebem eventos.
    pub fn start(options: Options, handler: Box<dyn Handler + Send>) -> Result<Self, DeviceError> {
        if !sys::has_desktop() {
            return Err(DeviceError::Unsupported);
        }
        let shared = Arc::new(Shared::default());
        // Sem fila: a resposta só é entregue a quem ainda a espera.
        let (ready, started) = sync_channel(0);
        let thread = std::thread::Builder::new()
            .name("kkvm-ganchos".into())
            .spawn({
                let shared = Arc::clone(&shared);
                move || serve(&options, handler, shared, &ready)
            })
            .map_err(|_| DeviceError::Unsupported)?;
        let mut pump = Self {
            shared,
            thread: Some(thread),
        };
        let answer = started
            .recv_timeout(PATIENCE)
            .unwrap_or(Err(DeviceError::Lost));
        drop(started);
        answer.inspect_err(|_| pump.stop(Duration::ZERO))?;
        Ok(pump)
    }

    /// Devolve a tecla reservada aos aplicativos.
    pub fn release(&self) {
        self.shared.post(RELEASE, 0);
    }

    /// Pede para terminar assim que nada mais falte soltar, ou em `tail`, e não espera.
    pub fn leave(&self, tail: Duration) {
        self.shared.post(LEAVE, tail.as_millis() as usize);
    }

    /// Termina e espera. Se a thread estiver presa, os ganchos são removidos daqui.
    pub fn stop(&mut self, tail: Duration) {
        let Some(thread) = self.thread.take() else {
            return;
        };
        self.leave(tail);
        let limit = Instant::now() + tail + PATIENCE;
        while !thread.is_finished() && Instant::now() < limit {
            std::thread::sleep(Duration::from_millis(1));
        }
        self.shared.unhook(KEYBOARD);
        self.shared.unhook(MOUSE);
    }

    /// Remove um gancho sem avisar ninguém, como o Windows faz com os lentos.
    #[cfg(test)]
    pub fn sabotage(&self, which: usize) {
        self.shared.unhook(which);
    }

    /// Janela que recebe os avisos do sistema.
    #[cfg(test)]
    pub fn window(&self) -> HWND {
        self.shared.window.load(Ordering::Acquire)
    }

    /// Prende a thread por um tempo, como faria um computador sobrecarregado. Volta com ela já presa.
    #[cfg(test)]
    pub fn stall(&self, time: Duration) {
        let before = self.shared.echoes.load(Ordering::Acquire);
        self.shared.post(STALL, time.as_millis() as usize);
        while self.shared.echoes.load(Ordering::Acquire) == before {
            std::thread::yield_now();
        }
    }
}

/// Vida da thread.
fn serve(
    options: &Options,
    handler: Box<dyn Handler>,
    shared: Arc<Shared>,
    ready: &SyncSender<Result<(), DeviceError>>,
) {
    #[cfg(test)]
    std::thread::sleep(Duration::from_millis(
        LATE.swap(0, Ordering::Relaxed).into(),
    ));
    let core = Rc::new(Core::new(handler, shared));
    CORE.set(Some(Rc::clone(&core)));
    let result = core.install(options);
    let running = result.is_ok();
    if running {
        core.handler.ready();
    }
    if ready.send(result).is_err() {
        // Quem pediu desistiu de esperar e não teria como encerrar esta thread.
        core.lose(DeviceError::Lost);
    } else if running {
        let mut message = MSG::default();
        // SAFETY: `message` é válida para escrita, e só mensagens desta thread são atendidas.
        while unsafe { GetMessageW(&mut message, null_mut(), 0, 0) } > 0 {
            // SAFETY: a mensagem acabou de ser recebida.
            unsafe { DispatchMessageW(&message) };
        }
    }
    CORE.set(None);
}

thread_local! {
    /// Os retornos de chamada do Windows não levam contexto: ele mora na thread que os recebe.
    static CORE: RefCell<Option<Rc<Core>>> = const { RefCell::new(None) };
}

/// Estado da thread. `SendInput` chama os ganchos desta thread antes de voltar, então qualquer método
/// pode ser interrompido por outro: nada aqui fica emprestado durante uma chamada.
struct Core {
    handler: Box<dyn Handler>,
    shared: Arc<Shared>,
    window: HWND,
    /// Marca das conferências desta thread.
    mark: usize,
    events: [Cell<HWINEVENTHOOK>; 2],
    power: Cell<HPOWERNOTIFY>,
    mouse: Cell<bool>,
    watch: Cell<Watch>,
    /// Chamadas de cada gancho.
    calls: [Cell<u32>; 2],
    /// Chamadas do gancho de mouse na última notícia de movimento do Raw Input.
    traced: Cell<u32>,
    /// Se o destino consumiu o último evento. Com o mouse capturado, o ponteiro fica parado.
    consuming: Cell<bool>,
    /// Janela sob o ponteiro parado.
    under: Cell<HWND>,
    lost: Cell<bool>,
    /// Quando terminar mesmo que falte soltar algo.
    deadline: Cell<Option<u32>>,
}

impl Core {
    fn new(handler: Box<dyn Handler>, shared: Arc<Shared>) -> Self {
        // SAFETY: valem só para esta thread. Sem a primeira, posições viriam na escala de um monitor.
        let id = unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
            GetCurrentThreadId()
        };
        let window = message_window();
        shared.window.store(window, Ordering::Release);
        Self {
            handler,
            shared,
            window,
            mark: sys::probe_mark(id),
            events: [Cell::new(null_mut()), Cell::new(null_mut())],
            power: Cell::new(0),
            mouse: Cell::new(false),
            watch: Cell::new(Watch::new(sys::clock(), sys::last_input())),
            calls: [Cell::new(0), Cell::new(0)],
            traced: Cell::new(0),
            consuming: Cell::new(false),
            under: Cell::new(null_mut()),
            lost: Cell::new(false),
            deadline: Cell::new(None),
        }
    }

    fn install(&self, options: &Options) -> Result<(), DeviceError> {
        let require = |ok: bool| ok.then_some(()).ok_or(DeviceError::Unsupported);
        require(!self.window.is_null())?;
        if !sys::receives_input() {
            return Err(DeviceError::SessionChanged);
        }
        // Primeiro o que encerra, depois o que captura.
        // SAFETY: a janela é desta thread e sobrevive a cada registro, desfeito em `drop`.
        unsafe {
            require(WTSRegisterSessionNotification(self.window, NOTIFY_FOR_THIS_SESSION) != 0)?;
            self.power.set(RegisterSuspendResumeNotification(
                self.window,
                DEVICE_NOTIFY_WINDOW_HANDLE,
            ));
        }
        require(self.power.get() != 0)?;
        for (slot, event) in self
            .events
            .iter()
            .zip([EVENT_SYSTEM_DESKTOPSWITCH, EVENT_SYSTEM_FOREGROUND])
        {
            // SAFETY: `on_event` tem a assinatura pedida e é chamada nesta thread.
            slot.set(unsafe {
                SetWinEventHook(
                    event,
                    event,
                    null_mut(),
                    Some(on_event),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                )
            });
            require(!slot.get().is_null())?;
        }
        if let Some(vk) = options.hotkey {
            for modifiers in 0..16u32 {
                // SAFETY: a janela é desta thread.
                let ok = unsafe {
                    RegisterHotKey(self.window, modifiers as i32, modifiers | MOD_NOREPEAT, vk)
                };
                // Combinada com modificadores ela pode ter outro dono. Sozinha, não.
                if modifiers == 0 && ok == 0 {
                    return Err(DeviceError::Busy);
                }
            }
        }
        self.hook(KEYBOARD, WH_KEYBOARD_LL, Some(on_key))?;
        if options.mouse {
            self.hook(MOUSE, WH_MOUSE_LL, Some(on_mouse))?;
            require(register_raw_mouse(self.window))?;
            self.mouse.set(true);
        }
        // SAFETY: a janela é desta thread, e a batida chega como mensagem.
        require(unsafe { SetTimer(self.window, 1, BEAT, None) } != 0)?;
        if options.mouse {
            let _ = (self.probe(KEYBOARD), self.probe(MOUSE));
        } else {
            self.probe(KEYBOARD)?;
        }
        Ok(())
    }

    fn hook(&self, which: usize, kind: i32, proc: HOOKPROC) -> Result<(), DeviceError> {
        // SAFETY: `proc` tem a assinatura de `kind` e vive no próprio executável.
        let handle =
            unsafe { SetWindowsHookExW(kind, proc, GetModuleHandleW(std::ptr::null()), 0) };
        if handle.is_null() {
            return Err(DeviceError::Unsupported);
        }
        self.shared.hooks[which].store(handle, Ordering::Release);
        Ok(())
    }

    /// Confere um gancho aplicando um evento inofensivo, que ele mesmo consome.
    fn probe(&self, which: usize) -> Result<(), DeviceError> {
        let input = if which == KEYBOARD {
            sys::key_input(VK_PROBE, 0, KEYEVENTF_KEYUP, self.mark)
        } else {
            let (x, y) = sys::cursor().ok_or(DeviceError::SessionChanged)?;
            sys::move_to_pixel(x, y, self.mark)
        };
        let before = self.shared.echoes.load(Ordering::Acquire);
        sys::send(&[input]);
        let seen = self.shared.echoes.load(Ordering::Acquire) != before;
        let mut watch = self.watch.get();
        watch.probed(sys::last_input());
        self.watch.set(watch);
        if seen { Ok(()) } else { Err(blame()) }
    }

    /// Conferência periódica.
    fn beat(&self) {
        let mut watch = self.watch.get();
        let check = watch.check(
            sys::clock(),
            sys::last_input(),
            [self.calls[KEYBOARD].get(), self.calls[MOUSE].get()],
        );
        self.watch.set(watch);
        if check.stalled {
            self.lose(blame());
        }
        if check.probe[KEYBOARD] {
            self.verify(KEYBOARD);
        }
        if check.probe[MOUSE] && self.mouse.get() {
            self.verify(MOUSE);
        }
        if self.consuming.get() {
            self.look_under();
        }
        self.try_leave();
    }

    /// Os cliques vão para a janela sob o ponteiro, mesmo parado. Se ela tem mais privilégio, o gancho
    /// não os vê, e eles agiriam aqui.
    fn look_under(&self) {
        let window = sys::under_cursor();
        if self.under.replace(window) != window && sys::outranks(window) {
            self.lose(DeviceError::Partial);
        }
    }

    fn verify(&self, which: usize) {
        if !self.lost.get()
            && let Err(reason) = self.probe(which)
        {
            self.lose(reason);
        }
    }

    fn lose(&self, reason: DeviceError) {
        if !self.lost.replace(true) {
            self.release();
            self.handler.lost(reason);
        }
    }

    fn release(&self) {
        for modifiers in 0..16 {
            // SAFETY: a janela é desta thread; um registro que não existe só devolve erro.
            unsafe { UnregisterHotKey(self.window, modifiers) };
        }
    }

    fn try_leave(&self) {
        if let Some(deadline) = self.deadline.get()
            && (!self.handler.busy() || sys::clock().wrapping_sub(deadline) < u32::MAX / 2)
        {
            // SAFETY: só marca o fim da fila desta thread.
            unsafe { PostQuitMessage(0) };
        }
    }

    /// Entrega um evento do gancho, medindo a demora: a desta resposta e a que o evento, de instante
    /// `time`, já esperou pela thread.
    fn deliver(
        &self,
        which: usize,
        mark: usize,
        time: u32,
        press: bool,
        handle: impl FnOnce(&dyn Handler) -> Verdict,
    ) -> Verdict {
        self.calls[which].set(self.calls[which].get().wrapping_add(1));
        if sys::is_probe(mark) {
            if mark != self.mark {
                return Verdict::Pass;
            }
            self.shared.echoes.fetch_add(1, Ordering::Release);
            return Verdict::Swallow;
        }
        let waited = sys::clock().wrapping_sub(time);
        let started = Instant::now();
        let verdict = handle(&*self.handler);
        if is_late(waited, started.elapsed() * 0) {
            self.handler.late(press);
            self.lose(DeviceError::Lost);
        }
        let consuming = self.mouse.get() && verdict == Verdict::Swallow;
        if self.consuming.replace(consuming) != consuming && consuming {
            self.look_under();
        }
        self.try_leave();
        verdict
    }

    /// Notícia do Raw Input. Ela não move nada: só testemunha que o gancho foi chamado, e diz de que
    /// tipo é o dispositivo.
    fn trace(&self, handle: LPARAM) {
        let Some(motion) = sys::raw_motion(handle) else {
            return;
        };
        if motion.mark == sys::OWN || sys::is_probe(motion.mark) {
            return;
        }
        self.handler.device(motion.absolute);
        let calls = self.calls[MOUSE].get();
        if self.traced.replace(calls) == calls {
            self.verify(MOUSE);
        }
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        self.shared.window.store(null_mut(), Ordering::Release);
        self.shared.unhook(KEYBOARD);
        self.shared.unhook(MOUSE);
        if self.mouse.get() {
            register_raw_mouse(null_mut());
        }
        self.release();
        // SAFETY: cada identificador foi criado por esta thread e é usado pela última vez.
        unsafe {
            for event in &self.events {
                if !event.get().is_null() {
                    UnhookWinEvent(event.get());
                }
            }
            if self.power.get() != 0 {
                UnregisterSuspendResumeNotification(self.power.get());
            }
            WTSUnRegisterSessionNotification(self.window);
            DestroyWindow(self.window);
        }
    }
}

/// Por que os ganchos não veem o que o sistema recebe.
fn blame() -> DeviceError {
    if !sys::receives_input() {
        DeviceError::SessionChanged
    } else if sys::outranks(sys::foreground()) {
        // Uma janela com mais privilégio está na frente e esconde a entrada dela.
        DeviceError::Partial
    } else {
        DeviceError::Lost
    }
}

/// Janela que só recebe mensagens. Nula quando o sistema recusa.
fn message_window() -> HWND {
    let name = windows_sys::w!("kkvm-ganchos");
    // SAFETY: a classe usa um procedimento deste executável e um nome estático. Registrar de novo só
    // devolve erro, e a classe anterior serve.
    unsafe {
        let module = GetModuleHandleW(std::ptr::null());
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(on_message),
            hInstance: module,
            lpszClassName: name,
            ..Default::default()
        });
        CreateWindowExW(
            0,
            name,
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            null_mut(),
            module,
            std::ptr::null(),
        )
    }
}

/// Pede notícias do mouse mesmo com outro programa em foco. Com janela nula, deixa de pedir.
///
/// O teclado nunca é registrado: se este processo tivesse uma janela em foco, o Windows deixaria de
/// chamar o gancho de teclado dele.
fn register_raw_mouse(window: HWND) -> bool {
    let device = RAWINPUTDEVICE {
        usUsagePage: 1,
        usUsage: 2,
        dwFlags: if window.is_null() {
            RIDEV_REMOVE
        } else {
            RIDEV_INPUTSINK
        },
        hwndTarget: window,
    };
    // SAFETY: um único dispositivo, com o tamanho da estrutura.
    unsafe { RegisterRawInputDevices(&device, 1, size_of::<RAWINPUTDEVICE>() as u32) != 0 }
}

fn core() -> Option<Rc<Core>> {
    CORE.with_borrow(Clone::clone)
}

unsafe extern "system" fn on_key(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32
        && let Some(core) = core()
    {
        // SAFETY: com `HC_ACTION`, `data` aponta para esta estrutura durante a chamada.
        let raw = unsafe { &*(data as *const KBDLLHOOKSTRUCT) };
        let event = KeyEvent {
            vk: raw.vkCode,
            scan: raw.scanCode,
            extended: raw.flags & LLKHF_EXTENDED != 0,
            down: raw.flags & LLKHF_UP == 0,
            injected: raw.flags & LLKHF_INJECTED != 0,
            time: raw.time,
            mark: raw.dwExtraInfo,
        };
        let verdict = core.deliver(KEYBOARD, event.mark, event.time, event.down, |h| {
            h.keyboard(&event)
        });
        if verdict == Verdict::Swallow {
            return 1;
        }
    }
    // SAFETY: repassa os argumentos recebidos. O primeiro é ignorado pelo sistema.
    unsafe { CallNextHookEx(null_mut(), code, message, data) }
}

unsafe extern "system" fn on_mouse(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32
        && let Some(core) = core()
    {
        // SAFETY: com `HC_ACTION`, `data` aponta para esta estrutura durante a chamada.
        let raw = unsafe { &*(data as *const MSLLHOOKSTRUCT) };
        let event = MouseEvent {
            message: message as u32,
            at: (raw.pt.x, raw.pt.y),
            data: (raw.mouseData >> 16) as u16 as i16,
            time: raw.time,
            mark: raw.dwExtraInfo,
        };
        let press = matches!(
            event.message,
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
        );
        let verdict = core.deliver(MOUSE, event.mark, event.time, press, |h| h.mouse(&event));
        if verdict == Verdict::Swallow {
            return 1;
        }
    }
    // SAFETY: repassa os argumentos recebidos. O primeiro é ignorado pelo sistema.
    unsafe { CallNextHookEx(null_mut(), code, message, data) }
}

unsafe extern "system" fn on_event(
    _: HWINEVENTHOOK,
    event: u32,
    _: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    let Some(core) = core() else { return };
    match event {
        EVENT_SYSTEM_DESKTOPSWITCH => core.lose(DeviceError::SessionChanged),
        // A janela nova pode ter mais privilégio, e aí os ganchos ficam cegos.
        EVENT_SYSTEM_FOREGROUND => core.verify(KEYBOARD),
        _ => {}
    }
}

unsafe extern "system" fn on_message(
    window: HWND,
    message: u32,
    value: WPARAM,
    data: LPARAM,
) -> LRESULT {
    if let Some(core) = core() {
        match (message, value as u32) {
            (WM_TIMER, _) => core.beat(),
            (WM_INPUT, _) => core.trace(data),
            (WM_HOTKEY, _) => {
                // SAFETY: só consulta a mensagem em andamento.
                let time = unsafe { GetMessageTime() } as u32;
                if core.handler.hotkey(time) {
                    core.lose(blame());
                }
            }
            (
                WM_WTSSESSION_CHANGE,
                WTS_SESSION_LOCK
                | WTS_SESSION_LOGOFF
                | WTS_CONSOLE_DISCONNECT
                | WTS_REMOTE_DISCONNECT,
            )
            | (WM_POWERBROADCAST, PBT_APMSUSPEND | PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND) => {
                core.lose(DeviceError::SessionChanged)
            }
            (RELEASE, _) => core.release(),
            #[cfg(test)]
            (STALL, time) => {
                core.shared.echoes.fetch_add(1, Ordering::Release);
                std::thread::sleep(Duration::from_millis(time.into()));
            }
            (LEAVE, tail) => {
                core.deadline.set(Some(sys::clock().wrapping_add(tail)));
                core.try_leave();
            }
            _ => {}
        }
    }
    // SAFETY: repassa os argumentos recebidos. Para `WM_INPUT` isso é obrigatório.
    unsafe { DefWindowProcW(window, message, value, data) }
}
