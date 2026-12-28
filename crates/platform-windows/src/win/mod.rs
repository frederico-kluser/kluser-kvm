//! Parte que fala com o Windows.

#[cfg(feature = "bench")]
pub mod bench;
mod capture;
mod diagnosis;
mod injector;
mod observer;
mod pump;
mod sys;
#[cfg(test)]
mod tests;

use kkvm_platform::{Cancel, Capture, DeviceError, Diagnosis, Injector, LocalWatch, Platform};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};

struct Windows;

/// Um pedido por captura ou aplicação ativa. O diagnóstico não muda o relógio.
struct Clock;

impl Clock {
    fn request() -> Option<Self> {
        // SAFETY: a API do sistema só recebe o período em milissegundos.
        (unsafe { windows_sys::Win32::Media::timeBeginPeriod(1) } == 0).then(|| Self)
    }
}

impl Drop for Clock {
    fn drop(&mut self) {
        // SAFETY: corresponde a um único pedido que teve sucesso, com o mesmo período.
        unsafe { windows_sys::Win32::Media::timeEndPeriod(1) };
    }
}

impl Platform for Windows {
    fn diagnosis(&self) -> Box<dyn Diagnosis> {
        Box::new(diagnosis::WindowsDiagnosis)
    }

    fn capture(&self) -> Result<Box<dyn Capture>, DeviceError> {
        require_desktop()?;
        Ok(Box::new(capture::HookCapture::default()))
    }

    fn injector(&self, cancel: &Cancel) -> Result<Box<dyn Injector>, DeviceError> {
        require_desktop()?;
        if cancel.is_cancelled() {
            return Err(DeviceError::Declined);
        }
        let observer = observer::Observer::shared()?;
        Ok(Box::new(injector::SendInputInjector::new(observer)))
    }

    fn local_watch(&self) -> Result<Box<dyn LocalWatch>, DeviceError> {
        require_desktop()?;
        Ok(Box::new(observer::KeyboardWatch::default()))
    }
}

fn require_desktop() -> Result<(), DeviceError> {
    sys::has_desktop()
        .then_some(())
        .ok_or(DeviceError::Unsupported)
}

/// Roda `body` com a plataforma aberta, aqui mesmo, e devolve o resultado dele.
///
/// Marca o processo como consciente da escala de cada monitor, para que toda posição seja em pixels
/// de verdade. Precisa vir antes de qualquer janela.
pub fn run(body: impl FnOnce(Box<dyn Platform>) -> i32 + Send + 'static) -> i32 {
    // SAFETY: só muda este processo. Se ele já tiver escolhido, a chamada devolve erro e nada muda.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    body(Box::new(Windows))
}

/// Derruba este processo na hora, e com ele os ganchos. Um encerramento comum avisaria antes cada biblioteca
/// carregada, com a entrada ainda capturada.
pub fn end_process() -> ! {
    // SAFETY: o pseudoidentificador deste processo vale sempre.
    unsafe { TerminateProcess(GetCurrentProcess(), 1) };
    std::process::abort()
}
