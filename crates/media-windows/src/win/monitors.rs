//! Os monitores deste computador, como o seletor e o adaptador de entrada os veem.

use kkvm_media::Area;
use windows::Graphics::Capture::GraphicsCaptureItem;
use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SDR_WHITE_LEVEL, DISPLAYCONFIG_SOURCE_DEVICE_NAME, DisplayConfigGetDeviceInfo,
    GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput6};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, InternalGetWindowText, IsWindowVisible,
};
use windows::core::{BOOL, Interface, Result, factory};

use super::gpu::Size;
use crate::place::{Monitor, Offer};

/// O que o seletor devolveria para um monitor. Não sai deste módulo: só diz o nome e o tamanho, e o que se captura
/// é sempre o que a pessoa escolheu.
fn item(monitor: &Monitor) -> Result<GraphicsCaptureItem> {
    let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    // SAFETY: se o monitor já saiu, a chamada falha.
    unsafe { interop.CreateForMonitor(HMONITOR(monitor.handle as *mut _)) }
}

/// Os monitores ligados agora. A thread precisa conhecer o DPI de cada monitor.
pub fn list() -> Vec<Monitor> {
    unsafe extern "system" fn add(handle: HMONITOR, _: HDC, _: *mut RECT, to: LPARAM) -> BOOL {
        let mut about = MONITORINFOEXW::default();
        about.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: a estrutura diz o próprio tamanho, e `to` é a lista de `list`, que espera a enumeração.
        unsafe {
            let base = (&raw mut about).cast::<MONITORINFO>();
            if GetMonitorInfoW(handle, base).as_bool() {
                let all = &mut *(to.0 as *mut Vec<Monitor>);
                all.push(Monitor {
                    handle: handle.0 as isize,
                    device: about.szDevice,
                    area: area(about.monitorInfo.rcMonitor),
                });
            }
        }
        true.into()
    }
    let mut all: Vec<Monitor> = Vec::new();
    // SAFETY: a função só usa a lista durante esta chamada.
    unsafe {
        let to = LPARAM((&raw mut all) as isize);
        let _ = EnumDisplayMonitors(None, None, Some(add), to);
    }
    #[cfg(test)]
    if let Some(edit) = &mut *pretend::MONITORS.lock().expect("monitores") {
        edit(&mut all);
    }
    all
}

fn area(rect: RECT) -> Area {
    Area {
        x: rect.left,
        y: rect.top,
        width: rect.right.abs_diff(rect.left),
        height: rect.bottom.abs_diff(rect.top),
    }
}

/// O que o seletor podia oferecer: cada monitor, com o nome e o tamanho que ele lhe daria, e cada janela, pelo
/// título. Nada é capturado para saber isso.
pub fn offers(monitors: &[Monitor]) -> Vec<Offer> {
    let named = |monitor: &Monitor| {
        let item = item(monitor).ok()?;
        Some(Offer::Monitor {
            name: item.DisplayName().ok()?.to_string_lossy(),
            size: size(&item)?,
            monitor: *monitor,
        })
    };
    let monitors = monitors.iter().filter_map(named);
    monitors
        .chain(titles().into_iter().map(Offer::Window))
        .collect()
}

/// Tamanho do maior monitor.
pub fn largest(monitors: &[Monitor]) -> Size {
    let side = |of: fn(&Area) -> u32| monitors.iter().map(|m| of(&m.area)).max().unwrap_or(0);
    (side(|area| area.width), side(|area| area.height))
}

/// Tamanho atual do que foi escolhido. O que deixou de existir não tem nenhum.
pub fn size(item: &GraphicsCaptureItem) -> Option<Size> {
    let size = item.Size().ok()?;
    let (width, height) = (size.Width.max(0) as u32, size.Height.max(0) as u32);
    (width > 0 && height > 0).then_some((width, height))
}

/// Títulos das janelas à vista.
fn titles() -> Vec<String> {
    unsafe extern "system" fn add(window: HWND, to: LPARAM) -> BOOL {
        let mut title = [0; 512];
        // SAFETY: `to` é a lista de `titles`, que espera a enumeração. O título vem do sistema. A pergunta comum iria à
        // janela, e uma deste programa só responde com a thread dela livre.
        unsafe {
            let length = InternalGetWindowText(window, &mut title);
            if length > 0 && IsWindowVisible(window).as_bool() {
                let all = &mut *(to.0 as *mut Vec<String>);
                all.push(String::from_utf16_lossy(&title[..length as usize]));
            }
        }
        true.into()
    }
    let mut all: Vec<String> = Vec::new();
    // SAFETY: a função só usa a lista durante esta chamada.
    let _ = unsafe { EnumWindows(Some(add), LPARAM((&raw mut all) as isize)) };
    all
}

/// Valor do branco comum na imagem da tela, se ela está em HDR. O 1 é o branco de uma tela sem HDR.
///
/// Se só alguns dos monitores possíveis estão em HDR, ou se eles têm brancos diferentes, a conversão fica com o
/// sistema.
pub fn white(monitors: &[Monitor], place: Option<Area>) -> Option<f32> {
    #[cfg(test)]
    if let Some(white) = *pretend::WHITE.lock().expect("branco") {
        return Some(white);
    }
    let possible = |m: &&Monitor| place.is_none_or(|place| m.area == place);
    let mut whites = monitors
        .iter()
        .filter(possible)
        .map(|m| is_hdr(m).then(|| white_of(m)).flatten());
    let first = whites.next()??;
    whites.all(|white| white == Some(first)).then_some(first)
}

fn is_hdr(monitor: &Monitor) -> bool {
    // SAFETY: só perguntas, sobre objetos criados aqui.
    let spaces = || unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        for card in 0.. {
            let card = factory.EnumAdapters1(card)?;
            for output in (0..).map_while(|n| card.EnumOutputs(n).ok()) {
                let about = output.cast::<IDXGIOutput6>()?.GetDesc1()?;
                if about.Monitor.0 as isize == monitor.handle {
                    return Ok(about.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020);
                }
            }
        }
        Ok::<_, windows::core::Error>(false)
    };
    spaces().unwrap_or(false)
}

/// O branco que a pessoa ajustou para programas comuns neste monitor.
fn white_of(monitor: &Monitor) -> Option<f32> {
    let (mut paths, mut modes) = (0, 0);
    // SAFETY: as listas têm o tamanho pedido pelo sistema, e cada pergunta diz o próprio tamanho.
    unsafe {
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes)
            .ok()
            .ok()?;
        let mut all = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
        let mut rest = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut paths,
            all.as_mut_ptr(),
            &mut modes,
            rest.as_mut_ptr(),
            None,
        )
        .ok()
        .ok()?;
        for path in &all[..paths as usize] {
            let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: path.sourceInfo.adapterId,
                    id: path.sourceInfo.id,
                },
                ..Default::default()
            };
            let mut level = DISPLAYCONFIG_SDR_WHITE_LEVEL {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
                    size: size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as u32,
                    adapterId: path.targetInfo.adapterId,
                    id: path.targetInfo.id,
                },
                ..Default::default()
            };
            if DisplayConfigGetDeviceInfo((&raw mut source).cast()) == 0
                && source.viewGdiDeviceName == monitor.device
                && DisplayConfigGetDeviceInfo((&raw mut level).cast()) == 0
            {
                // Em milésimos do branco de uma tela sem HDR.
                return Some(level.SDRWhiteLevel as f32 / 1_000.0).filter(|white| *white > 0.0);
            }
        }
    }
    None
}

/// Para os ensaios: o que mudaria se alguém mexesse nos monitores.
#[cfg(test)]
pub mod pretend {
    use std::sync::Mutex;

    use super::Monitor;

    pub type Edit = Box<dyn FnMut(&mut Vec<Monitor>) + Send>;

    pub static MONITORS: Mutex<Option<Edit>> = Mutex::new(None);
    /// O branco de uma tela em HDR.
    pub static WHITE: Mutex<Option<f32>> = Mutex::new(None);
}
