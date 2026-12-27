//! Chamadas curtas ao Windows, cada uma com a resposta já interpretada.

use std::ptr::null_mut;
use std::sync::OnceLock;
use std::time::Duration;

use kkvm_platform::{KeyUsage, Monitor, order_monitors};
use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, GetLastError, HWND, LPARAM, POINT, RECT,
};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
};
use windows_sys::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL,
    TOKEN_QUERY, TokenIntegrityLevel,
};
use windows_sys::Win32::System::StationsAndDesktops::{
    GetProcessWindowStation, GetThreadDesktop, GetUserObjectInformationW, UOI_FLAGS, UOI_IO,
    USEROBJECTFLAGS,
};
use windows_sys::Win32::System::SystemInformation::{GetTickCount, OSVERSIONINFOW};
use windows_sys::Win32::System::SystemServices::SECURITY_MANDATORY_HIGH_RID;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThreadId, OpenProcessToken,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetLastInputInfo, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    LASTINPUTINFO, MAPVK_VK_TO_VSC_EX, MAPVK_VSC_TO_VK_EX, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT, MapVirtualKeyW, SendInput,
};
use windows_sys::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, MOUSE_MOVE_ABSOLUTE, RAWINPUT, RAWINPUTHEADER, RID_INPUT,
    RIM_TYPEMOUSE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, GetSystemMetrics, MONITORINFOF_PRIMARY, PostMessageW,
    RegisterWindowMessageW, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_SWAPBUTTON,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SPI_GETKEYBOARDDELAY, SPI_GETKEYBOARDSPEED, SPI_GETMOUSE,
    SPI_GETMOUSESPEED, SystemParametersInfoW, WSF_VISIBLE, WindowFromPoint,
};

use crate::keys::{Seen, resolve, scan_from_vk};
use crate::pointer::{absolute, cadence};

/// Marca da entrada aplicada por este programa. A captura não a trata como entrada da pessoa.
pub const OWN: usize = 0x4D4B_564D;

/// Marca das conferências, com 24 bits para dizer de quem é cada uma.
const PROBE: usize = 0x4B00_0000;

/// Marca das conferências da thread `id`. Com duas threads de ganchos vivas, cada uma responde só
/// pelas próprias: consumir a da outra a faria parecer perdida. Os números são múltiplos de 4.
pub fn probe_mark(id: u32) -> usize {
    PROBE | (id as usize >> 2) & 0x00FF_FFFF
}

pub fn is_probe(mark: usize) -> bool {
    mark & !0x00FF_FFFF == PROBE
}

pub fn key_input(vk: u16, scan: u16, flags: u32, mark: usize) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: mark,
            },
        },
    }
}

pub fn mouse_input(dx: i32, dy: i32, data: i32, flags: u32, mark: usize) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: mark,
            },
        },
    }
}

/// Movimento que deixa o ponteiro no pixel (`x`, `y`) do desktop virtual, ou no mais próximo.
pub fn move_to_pixel(x: i32, y: i32, mark: usize) -> INPUT {
    let [left, top, width, height] = [
        SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
        SM_CXVIRTUALSCREEN,
        SM_CYVIRTUALSCREEN,
    ]
    .map(metric);
    mouse_input(
        absolute(x, left, width),
        absolute(y, top, height),
        0,
        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
        mark,
    )
}

/// Aplica os eventos e devolve quantos o sistema aceitou.
pub fn send(inputs: &[INPUT]) -> usize {
    // SAFETY: ponteiro e quantidade vêm da mesma fatia, e o tamanho é o da estrutura.
    unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            size_of::<INPUT>() as i32,
        ) as usize
    }
}

/// Relógio dos eventos, em milissegundos. Dá a volta a cada 49 dias.
pub fn clock() -> u32 {
    // SAFETY: só lê um contador.
    unsafe { GetTickCount() }
}

/// Instante, em [`clock`], da última entrada que o sistema recebeu de qualquer origem.
pub fn last_input() -> u32 {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `info` é válida para escrita e informa o próprio tamanho.
    unsafe { GetLastInputInfo(&mut info) };
    info.dwTime
}

/// Posição do ponteiro, ou `None` quando a área de trabalho não está ao alcance.
pub fn cursor() -> Option<(i32, i32)> {
    let mut at = POINT::default();
    // SAFETY: `at` é válida para escrita.
    (unsafe { GetCursorPos(&mut at) } != 0).then_some((at.x, at.y))
}

/// Se o sistema dá a tecla ou o botão como pressionado, por dedo ou por programa.
pub fn is_down(vk: u32) -> bool {
    // SAFETY: só lê o estado; códigos desconhecidos devolvem zero.
    unsafe { GetAsyncKeyState(vk as i32) < 0 }
}

/// Teclas que o sistema dá como pressionadas.
pub fn held_keys() -> impl Iterator<Item = KeyUsage> {
    // De 0x10 a 0x12 estão os modificadores sem o lado, repetidos adiante com ele.
    (0x08..=0xFE)
        .filter(|vk| !(0x10..=0x12).contains(vk) && is_down(*vk))
        .filter_map(|vk| {
            let (scan, extended) = scan_from_vk(vk, scan_of(vk));
            match resolve(vk, scan, extended) {
                Seen::Key(key) => Some(key),
                _ => None,
            }
        })
}

/// Botões que o sistema dá como pressionados, na ordem que a pessoa escolheu para eles.
pub fn held_buttons() -> impl Iterator<Item = u8> {
    // O estado é o do botão físico: esquerdo, direito, do meio e os dois laterais.
    let physical = if buttons_swapped() {
        [2, 1, 4, 5, 6]
    } else {
        [1, 2, 4, 5, 6]
    };
    (1..)
        .zip(physical)
        .filter(|(_, vk)| is_down(*vk))
        .map(|(button, _)| button)
}

/// Scan code de um código virtual no layout desta thread, com o prefixo no byte alto.
pub fn scan_of(vk: u32) -> u32 {
    // SAFETY: consulta uma tabela; códigos desconhecidos devolvem zero.
    unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_VSC_EX) }
}

/// Código virtual de um scan code, com o prefixo no byte alto.
pub fn vk_of(scan: u32) -> u32 {
    // SAFETY: consulta uma tabela; códigos desconhecidos devolvem zero.
    unsafe { MapVirtualKeyW(scan, MAPVK_VSC_TO_VK_EX) }
}

fn metric(index: i32) -> i32 {
    // SAFETY: só lê uma medida do sistema.
    unsafe { GetSystemMetrics(index) }
}

/// Se a pessoa trocou o botão principal com o secundário.
pub fn buttons_swapped() -> bool {
    metric(SM_SWAPBUTTON) != 0
}

/// Preferência do sistema formada por `N` inteiros de 32 bits.
fn preference<const N: usize>(action: u32) -> Option<[i32; N]> {
    let mut value = [0; N];
    // SAFETY: quem chama usa, para cada `action`, o `N` que ela documenta.
    let ok = unsafe { SystemParametersInfoW(action, 0, value.as_mut_ptr().cast(), 0) };
    (ok != 0).then_some(value)
}

/// Se um deslocamento aplicado vira a mesma quantidade de pixels: velocidade no meio e sem
/// aceleração.
pub fn pointer_is_linear() -> bool {
    preference(SPI_GETMOUSE).is_some_and(|[_, _, acceleration]| acceleration == 0)
        && preference(SPI_GETMOUSESPEED) == Some([10])
}

/// Espera e intervalo de repetição que a pessoa escolheu para o teclado.
pub fn keyboard_cadence() -> (Duration, Duration) {
    let [delay] = preference(SPI_GETKEYBOARDDELAY).unwrap_or([1]);
    let [speed] = preference(SPI_GETKEYBOARDSPEED).unwrap_or([31]);
    cadence(delay, speed)
}

/// Notícia de movimento do Raw Input.
pub struct RawMotion {
    /// O dispositivo informa posição, e não deslocamento.
    pub absolute: bool,
    /// Marca de quem aplicou, ou zero.
    pub mark: usize,
}

/// Interpreta `WM_INPUT`. Só movimento interessa.
pub fn raw_motion(handle: LPARAM) -> Option<RawMotion> {
    let mut input = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    // SAFETY: `input` tem `size` bytes, e um identificador vencido só produz erro.
    let read = unsafe {
        GetRawInputData(
            handle as HRAWINPUT,
            RID_INPUT,
            (&raw mut input).cast(),
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    if read == u32::MAX || read == 0 || input.header.dwType != RIM_TYPEMOUSE {
        return None;
    }
    // SAFETY: o tipo conferido acima diz qual campo da união o sistema preencheu.
    let mouse = unsafe { input.data.mouse };
    let absolute = mouse.usFlags & MOUSE_MOVE_ABSOLUTE != 0;
    (absolute || mouse.lLastX != 0 || mouse.lLastY != 0).then_some(RawMotion {
        absolute,
        mark: mouse.ulExtraInformation as usize,
    })
}

/// Janela em primeiro plano. Pode não haver nenhuma por um instante.
pub fn foreground() -> HWND {
    // SAFETY: só consulta.
    unsafe { GetForegroundWindow() }
}

/// Janela visível sob o ponteiro.
pub fn under_cursor() -> HWND {
    let Some((x, y)) = cursor() else {
        return null_mut();
    };
    // SAFETY: só consulta.
    unsafe { WindowFromPoint(POINT { x, y }) }
}

/// Nível de integridade deste processo, ou `None` se o sistema não responder.
fn integrity() -> Option<u32> {
    let mut token = null_mut();
    // SAFETY: `token` é válida para escrita, e o pseudoidentificador do processo não se fecha.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return None;
    }
    // A estrutura e, logo depois, o identificador para o qual ela aponta. `u64` garante o alinhamento.
    let mut buffer = [0u64; 16];
    let mut size = 0;
    // SAFETY: o sistema escreve no máximo o tamanho informado, e a ficha é usada pela última vez.
    let ok = unsafe {
        let ok = GetTokenInformation(
            token,
            TokenIntegrityLevel,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer) as u32,
            &mut size,
        );
        CloseHandle(token);
        ok
    };
    if ok == 0 {
        return None;
    }
    // SAFETY: a chamada preencheu a estrutura, e o identificador que ela aponta está em `buffer`.
    // O nível é a última parte dele.
    unsafe {
        let sid = (*buffer.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        let last = u32::from(*GetSidSubAuthorityCount(sid)).checked_sub(1)?;
        Some(*GetSidSubAuthority(sid, last))
    }
}

/// Se este processo já roda como administrador. Ele nunca pede para rodar assim.
pub fn is_elevated() -> bool {
    static ANSWER: OnceLock<bool> = OnceLock::new();
    *ANSWER.get_or_init(|| integrity() >= Some(SECURITY_MANDATORY_HIGH_RID as u32))
}

/// Se a janela é de um programa com mais privilégio que este. O Windows descarta, sem erro, as teclas
/// e os cliques que vão para ele, e também os esconde dos ganchos.
///
/// Um programa comum pode não conseguir consultar o privilégio de outro. Mas o Windows também recusa
/// mensagens para quem tem mais, e aí o erro diz o motivo. Esta mensagem tem um nome só nosso:
/// ninguém reage a ela.
pub fn outranks(window: HWND) -> bool {
    static QUESTION: OnceLock<u32> = OnceLock::new();
    if window.is_null() {
        return false;
    }
    // SAFETY: nome estático. A mensagem não leva ponteiros, e uma janela que não existe mais só produz
    // outro erro.
    unsafe {
        let question =
            *QUESTION.get_or_init(|| RegisterWindowMessageW(windows_sys::w!("kkvm-conferencia")));
        PostMessageW(window, question, 0, 0) == 0 && GetLastError() == ERROR_ACCESS_DENIED
    }
}

/// Se este processo está em uma sessão com tela. Serviços não estão.
pub fn has_desktop() -> bool {
    let mut flags = USEROBJECTFLAGS::default();
    let mut needed = 0;
    // SAFETY: `flags` é válida para escrita e tem o tamanho informado.
    let ok = unsafe {
        GetUserObjectInformationW(
            GetProcessWindowStation().cast(),
            UOI_FLAGS,
            (&raw mut flags).cast(),
            size_of::<USEROBJECTFLAGS>() as u32,
            &mut needed,
        )
    };
    ok != 0 && flags.dwFlags & WSF_VISIBLE as u32 != 0
}

/// Se a entrada está chegando a esta área de trabalho. Com a tela bloqueada, na de Ctrl+Alt+Del e no
/// pedido de administrador, ela vai para outra.
pub fn receives_input() -> bool {
    let mut active = 0i32;
    let mut needed = 0;
    // SAFETY: `active` é válida para escrita e tem o tamanho informado.
    let ok = unsafe {
        GetUserObjectInformationW(
            GetThreadDesktop(GetCurrentThreadId()).cast(),
            UOI_IO,
            (&raw mut active).cast(),
            size_of::<i32>() as u32,
            &mut needed,
        )
    };
    ok != 0 && active != 0
}

/// Número de compilação do Windows.
pub fn build() -> u32 {
    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: `version` é válida para escrita e informa o próprio tamanho.
    unsafe { RtlGetVersion(&mut version) };
    version.dwBuildNumber
}

/// Monitores ativos, em pixels do desktop virtual.
pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn each(
        handle: HMONITOR,
        _: HDC,
        _: *mut RECT,
        list: LPARAM,
    ) -> windows_sys::core::BOOL {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (mut dpi, mut other) = (96, 96);
        // SAFETY: `list` é o vetor de `monitors`, vivo e sem outro uso durante a enumeração, e as
        // demais variáveis são válidas para escrita.
        let (list, ok) = unsafe {
            GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi, &mut other);
            (
                &mut *(list as *mut Vec<Monitor>),
                GetMonitorInfoW(handle, &mut info),
            )
        };
        if ok != 0 {
            let area = info.rcMonitor;
            list.push(Monitor {
                index: 0,
                x: area.left,
                y: area.top,
                width: u32::try_from(area.right - area.left).unwrap_or(0),
                height: u32::try_from(area.bottom - area.top).unwrap_or(0),
                scale_milli: dpi * 1_000 / 96,
                primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
            });
        }
        1
    }
    let mut list: Vec<Monitor> = Vec::new();
    // SAFETY: a função só é chamada durante esta chamada, com o ponteiro passado aqui.
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            std::ptr::null(),
            Some(each),
            (&raw mut list) as LPARAM,
        )
    };
    order_monitors(list)
}
