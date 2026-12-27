//! O seletor do sistema, onde a pessoa escolhe o que mostrar.
//!
//! Ele tem quatro hábitos que o Windows não documenta:
//!
//! - a janela-dona precisa estar à vista e na frente das outras. Se não está, ele termina sozinho em poucos
//!   milissegundos, sem aparecer, como se a pessoa o tivesse fechado. Por isso a dona é uma janela sem tamanho, e
//!   o seletor só é pedido quando ela chega à frente;
//! - cancelar a operação ou destruir a dona não o fecha. Só a moldura dele, que é uma janela do Explorer, atende
//!   a um pedido de fechar;
//! - ele aparece no meio da dona. Ela fica no meio da janela deste programa, onde a pessoa está olhando;
//! - pedido um segundo depois de outro fechar, ele às vezes vem vazio, e fica assim ou some sozinho. Nada é reaberto
//!   aqui: acaba como uma desistência, e a pessoa pede de novo.

use std::sync::Once;
use std::sync::mpsc::{Sender, channel};
use std::thread::sleep;
use std::time::{Duration, Instant};

use kkvm_media::End;
use windows::Foundation::IAsyncOperation;
use windows::Graphics::Capture::{GraphicsCaptureItem, GraphicsCapturePicker};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::IInitializeWithWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumWindows, GetClassNameW,
    GetForegroundWindow, GetMessageW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, MSG,
    PM_REMOVE, PeekMessageW, PostMessageW, RegisterClassW, SW_HIDE, SWP_NOACTIVATE, SWP_NOSIZE,
    SWP_NOZORDER, SWP_SHOWWINDOW, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, WM_APP,
    WM_CLOSE, WM_DESTROY, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{BOOL, HRESULT, HSTRING, Interface, Result, w};

use super::share::{Line, end_of};

/// Título da dona. O seletor o mostra no alto dele, depois de “Capturar com”.
const TITLE: &str = "Kluser KVM";
/// Há algo a ver: a pessoa respondeu, ou mandaram fechar.
const LOOK: u32 = WM_APP;
const GONE: u32 = WM_APP + 1;
/// De quanto em quanto tempo olhar mesmo sem aviso, para abrir ou fechar assim que der.
const AGAIN_MS: u32 = 50;
/// Depois disto o seletor não vai mais fechar.
const PATIENCE: Duration = Duration::from_secs(10);

/// A janela em primeiro plano tem de pertencer ao painel. Confere de novo
/// depois do lançamento do auxiliar e antes de cada tentativa de ativação.
pub(super) fn in_front(parent: u32) -> Option<HWND> {
    // SAFETY: só lê a janela ativa e pergunta o identificador do processo.
    unsafe {
        let mut id = 0;
        let front = GetForegroundWindow();
        GetWindowThreadProcessId(front, Some(&mut id));
        (id != 0 && id == parent).then_some(front)
    }
}

/// Abre o seletor e espera a pessoa.
pub fn pick(line: &Line, parent: u32) -> std::result::Result<GraphicsCaptureItem, End> {
    // A janela sem tamanho é um popup do painel. O vínculo permite que o
    // Windows devolva a ativação a ele quando o seletor do sistema sumir.
    // A pessoa pode ter mudado de programa durante o lançamento do auxiliar.
    let front = loop {
        if line.is_stopped() {
            return Err(End::Cancelled);
        }
        if let Some(front) = in_front(parent) {
            break front;
        }
        sleep(Duration::from_millis(AGAIN_MS.into()));
    };
    let owner = Owner::new(front).map_err(|e| end_of(&e))?;
    line.opens_picker(Some(owner.window));
    let answer = owner.ask(line, parent);
    line.opens_picker(None);
    answer
}

/// Faz a thread do seletor olhar se há o que fazer. Serve para qualquer thread.
pub fn wake(owner: HWND) {
    // SAFETY: só põe uma mensagem na fila. Se a janela já não existe, falha.
    let _ = unsafe { PostMessageW(Some(owner), LOOK, WPARAM(0), LPARAM(0)) };
}

/// Janela-dona do seletor.
struct Owner {
    window: HWND,
}

/// Um seletor pedido ao sistema.
struct Open {
    /// O pedido vive até a resposta.
    asked: IAsyncOperation<GraphicsCaptureItem>,
    /// Janela deste programa que estava na frente, e que volta a ficar.
    front: HWND,
    /// Molduras que já existiam, de outra cópia deste programa.
    others: Vec<HWND>,
}

impl Owner {
    fn new(front: HWND) -> Result<Self> {
        static CLASS: Once = Once::new();
        let class = w!("KluserKvmSeletor");
        // SAFETY: a classe e a janela são deste módulo, com textos que vivem até o fim das chamadas.
        unsafe {
            let module = GetModuleHandleW(None)?.into();
            CLASS.call_once(|| {
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(procedure),
                    hInstance: module,
                    lpszClassName: class,
                    ..Default::default()
                });
            });
            let window = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class,
                &HSTRING::from(TITLE),
                WS_POPUP,
                0,
                0,
                0,
                0,
                Some(front),
                None,
                Some(module),
                None,
            )?;
            SetTimer(Some(window), 1, AGAIN_MS, None);
            Ok(Self { window })
        }
    }

    /// Atende a janela até a pessoa responder ou alguém mandar parar.
    fn ask(&self, line: &Line, parent: u32) -> std::result::Result<GraphicsCaptureItem, End> {
        let (tell, answers) = channel();
        let mut open: Option<Open> = None;
        let mut stopping: Option<Instant> = None;
        let mut message = MSG::default();
        let answer = loop {
            if line.is_stopped() {
                let since = *stopping.get_or_insert_with(Instant::now);
                match &open {
                    // O seletor pode ainda estar aparecendo: repete até ele responder.
                    Some(open) if since.elapsed() < PATIENCE => open.close(),
                    _ => return Err(End::Cancelled),
                }
            } else if open.is_none()
                && let Some(front) = self.come_forward(parent)
            {
                let others = frames();
                let asked = self.open_picker(tell.clone()).map_err(|e| end_of(&e))?;
                open = Some(Open {
                    asked,
                    front,
                    others,
                });
            }
            // SAFETY: a mensagem é nossa, e a fila é a desta thread.
            unsafe {
                if !GetMessageW(&mut message, None, 0, 0).as_bool()
                    || (message.message == GONE && message.hwnd.is_invalid())
                {
                    return Err(End::Failed);
                }
                DispatchMessageW(&message);
            }
            if let Ok(answer) = answers.try_recv() {
                break answer;
            }
        };
        if let Some(open) = open {
            // A resposta de `when` já retirou o resultado. Só agora se pode liberar
            // a operação. Um pedido ainda pendente nunca passa por aqui.
            let _ = open.asked.Close();
            // Quem encerrou só volta quando não há mais nada à vista.
            if let Some(since) = stopping {
                wait_for_close(since, || open.is_shown());
            }
            give_back(self.window, open.front, parent, || open.is_shown());
        }
        resolve(answer, line)
    }

    fn open_picker(
        &self,
        tell: Sender<Result<GraphicsCaptureItem>>,
    ) -> Result<IAsyncOperation<GraphicsCaptureItem>> {
        let picker = GraphicsCapturePicker::new()?;
        // SAFETY: a janela é desta thread e vive mais que o seletor.
        unsafe {
            picker
                .cast::<IInitializeWithWindow>()?
                .Initialize(self.window)
        }?;
        // Um número, porque o tipo não muda de thread.
        let window = self.window.0 as isize;
        let asked = picker.PickSingleItemAsync()?;
        asked.when(move |answer| {
            let _ = tell.send(answer);
            wake(HWND(window as *mut _));
        })?;
        Ok(asked)
    }

    /// Põe a dona na frente, no meio da janela que a pessoa está usando, e devolve essa janela. `None` enquanto
    /// ela não é deste programa: o Windows não deixa tomar a frente de outro, e o seletor espera a pessoa voltar.
    fn come_forward(&self, parent: u32) -> Option<HWND> {
        // SAFETY: chamadas sobre a nossa janela, e perguntas sobre a que está na frente.
        unsafe {
            let front = in_front(parent)?;
            let mut place = RECT::default();
            GetWindowRect(front, &mut place).ok()?;
            let x = i32::midpoint(place.left, place.right);
            let y = i32::midpoint(place.top, place.bottom);
            let how = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW;
            SetWindowPos(self.window, None, x, y, 0, 0, how).ok()?;
            let _ = SetForegroundWindow(self.window);
            if GetForegroundWindow() == self.window {
                return Some(front);
            }
            let _ = ShowWindow(self.window, SW_HIDE);
            None
        }
    }
}

/// A moldura do sistema pode ainda estar devolvendo o foco à dona. A mudança
/// de fila entre processos também é assíncrona. Atender as duas antes de
/// destruir a dona, sem tomar a frente se a pessoa trocou de programa.
pub(super) fn give_back(owner: HWND, panel: HWND, parent: u32, shown: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_millis(500);
    let mut settled = None;
    while Instant::now() < until {
        // SAFETY: só a thread da janela despacha as mensagens dela. A
        // fila também recebe avisos do WinRT sem uma janela de destino.
        unsafe {
            let mut message = MSG::default();
            if PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
            let visible = shown();
            let mut pid = 0;
            GetWindowThreadProcessId(panel, Some(&mut pid));
            if pid != parent {
                break;
            }
            let active = GetForegroundWindow();
            // A janela original pode voltar por um instante antes de o
            // Windows ativar o popup. Espere a moldura sumir e a ativação
            // ficar estável. Se outro programa está na frente, só observe.
            if !visible && active == panel {
                let since = settled.get_or_insert_with(Instant::now);
                if since.elapsed() >= Duration::from_millis(AGAIN_MS.into()) {
                    break;
                }
            } else {
                settled = None;
                if active == owner {
                    let _ = SetForegroundWindow(panel);
                }
            }
        }
        sleep(Duration::from_millis(5));
    }
}

fn wait_for_close(since: Instant, mut shown: impl FnMut() -> bool) {
    while since.elapsed() < PATIENCE && shown() {
        sleep(Duration::from_millis(5));
    }
}

fn resolve<T>(answer: Result<T>, line: &Line) -> std::result::Result<T, End> {
    match answer {
        // Uma escolha feita enquanto alguém mandava parar não vale.
        _ if line.is_stopped() => Err(End::Cancelled),
        // Sem escolha, o sistema devolve nada, sem erro.
        Err(e) if e.code() == HRESULT(0) => Err(End::Cancelled),
        answer => answer.map_err(|e| end_of(&e)),
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        // SAFETY: a janela é desta thread, porque `Owner` não sai dela.
        let _ = unsafe { DestroyWindow(self.window) };
    }
}

impl Open {
    fn frames(&self) -> impl Iterator<Item = HWND> {
        let all = frames().into_iter();
        all.filter(|frame| !self.others.contains(frame))
    }

    fn is_shown(&self) -> bool {
        self.frames().next().is_some()
    }

    fn close(&self) {
        for frame in self.frames() {
            // SAFETY: só põe uma mensagem na fila da moldura do nosso seletor.
            let _ = unsafe { PostMessageW(Some(frame), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
    }
}

/// Molduras de seletores com a nossa dona. O título delas leva o da dona, e o resto muda com o idioma.
pub fn frames() -> Vec<HWND> {
    unsafe extern "system" fn add(window: HWND, to: LPARAM) -> BOOL {
        let (mut class, mut title) = ([0; 64], [0; 256]);
        // SAFETY: `to` é a lista de `frames`, que espera a enumeração.
        unsafe {
            let length = GetClassNameW(window, &mut class) as usize;
            if String::from_utf16_lossy(&class[..length]) == "ApplicationFrameWindow" {
                let length = GetWindowTextW(window, &mut title) as usize;
                if String::from_utf16_lossy(&title[..length]).contains(TITLE) {
                    (*(to.0 as *mut Vec<HWND>)).push(window);
                }
            }
        }
        true.into()
    }
    let mut all: Vec<HWND> = Vec::new();
    // SAFETY: a função só usa a lista durante esta chamada.
    let _ = unsafe { EnumWindows(Some(add), LPARAM((&raw mut all) as isize)) };
    all
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    first: WPARAM,
    second: LPARAM,
) -> LRESULT {
    match message {
        // Só este módulo fecha a dona.
        WM_CLOSE => LRESULT(0),
        // Perder a janela do painel também pode destruir seu popup. O timer
        // já não acordará a fila. A mesma thread ainda pode vir a capturar.
        WM_DESTROY => {
            // SAFETY: sem destino, a mensagem fica na fila desta thread.
            let _ = unsafe { PostMessageW(None, GONE, WPARAM(0), LPARAM(0)) };
            LRESULT(0)
        }
        // SAFETY: repassa ao sistema o que ele mandou.
        _ => unsafe { DefWindowProcW(window, message, first, second) },
    }
}

#[test]
fn encerrar_vence_a_escolha_tardia() {
    let line = Line::default();
    assert_eq!(resolve(Ok(1), &line), Ok(1));
    line.finish();
    line.stop();
    assert_eq!(resolve(Ok(2), &line), Err(End::Cancelled));
}

#[test]
fn espera_a_moldura_sumir_e_respeita_o_prazo() {
    let mut frames = [true, true, false].into_iter();
    wait_for_close(Instant::now(), || {
        frames.next().expect("a moldura já sumiu")
    });
    assert_eq!(frames.len(), 0);
    wait_for_close(Instant::now() - PATIENCE, || panic!("o prazo já venceu"));
}
