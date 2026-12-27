//! O que este computador consegue fazer agora. O Windows não tem permissão a pedir para teclado e
//! mouse, então consultar e pedir dão a mesma resposta.

use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::OnceLock;

use kkvm_platform::{
    Availability, Backend, Capability, Diagnosis, Function, Limitation, Missing, SessionKind,
};
use windows_sys::core::GUID;

use super::{capture, injector, sys};

/// Primeira compilação do Windows 11. Nada aqui foi ensaiado em versões anteriores.
const WINDOWS_11: u32 = 22_000;

/// Diagnóstico deste processo.
pub struct WindowsDiagnosis;

impl WindowsDiagnosis {
    /// O que impede qualquer função que dependa da tela.
    fn missing(&self) -> Option<(Missing, &'static str)> {
        if !sys::has_desktop() || !sys::receives_input() {
            let help = "Abra o programa na sua área de trabalho, com a tela desbloqueada.";
            Some((Missing::GraphicalSession, help))
        } else if sys::build() < WINDOWS_11 {
            let help = "O programa precisa do Windows 11.";
            Some((Missing::SystemVersion, help))
        } else {
            None
        }
    }

    fn on_desktop(
        &self,
        function: Function,
        backend: Backend,
        limitations: Vec<Limitation>,
    ) -> Capability {
        match self.missing() {
            Some((missing, help)) => unavailable(function, missing, help),
            None => granted(function, backend, limitations),
        }
    }
}

fn granted(function: Function, backend: Backend, limitations: Vec<Limitation>) -> Capability {
    Capability {
        function,
        availability: Availability::Granted,
        backend: Some(backend),
        limitations,
        help: None,
    }
}

fn unavailable(function: Function, missing: Missing, help: &'static str) -> Capability {
    Capability {
        function,
        availability: Availability::Unavailable(missing),
        backend: None,
        limitations: Vec::new(),
        help: Some(help),
    }
}

impl Diagnosis for WindowsDiagnosis {
    fn session(&self) -> SessionKind {
        if sys::has_desktop() {
            SessionKind::WindowsDesktop
        } else {
            SessionKind::None
        }
    }

    fn check(&self, function: Function) -> Capability {
        match function {
            Function::Control => self.on_desktop(function, Backend::Win32, capture::limitations()),
            Function::Receive => self.on_desktop(function, Backend::Win32, injector::limitations()),
            Function::ShareScreen if self.missing().is_none() && !can_capture_screen() => {
                let help = "Esta edição do Windows não oferece captura de tela a programas.";
                unavailable(function, Missing::SystemVersion, help)
            }
            Function::ShareScreen => {
                self.on_desktop(function, Backend::GraphicsCapture, Vec::new())
            }
            // O firewall pergunta à pessoa no primeiro uso, e a resposta não é consultada aqui.
            Function::Discover => Capability {
                availability: Availability::Unverified,
                help: Some("Se o Windows perguntar, permita o programa em redes privadas."),
                ..granted(function, Backend::Mdns, Vec::new())
            },
        }
    }

    fn request(&self, function: Function) -> Capability {
        self.check(function)
    }
}

/// Se o Windows oferece `Windows.Graphics.Capture`, na resposta do próprio sistema.
fn can_capture_screen() -> bool {
    static ANSWER: OnceLock<bool> = OnceLock::new();
    // Em outra thread: a consulta inicializa o COM, e isso não pode sobrar para quem chamou.
    *ANSWER.get_or_init(|| {
        std::thread::spawn(ask_graphics_capture)
            .join()
            .unwrap_or(false)
    })
}

#[link(name = "combase.dll", kind = "raw-dylib", modifiers = "+verbatim")]
unsafe extern "system" {
    fn RoInitialize(kind: i32) -> i32;
    fn RoUninitialize();
    fn RoGetActivationFactory(
        class: *mut c_void,
        interface: *const GUID,
        factory: *mut *mut c_void,
    ) -> i32;
    fn WindowsCreateString(text: *const u16, length: u32, string: *mut *mut c_void) -> i32;
    fn WindowsDeleteString(string: *mut c_void) -> i32;
}

/// Tabela de `IGraphicsCaptureSessionStatics`, com só o que é usado.
#[repr(C)]
struct SessionStatics {
    _query_and_add_ref: [usize; 2],
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    _inspectable: [usize; 3],
    is_supported: unsafe extern "system" fn(*mut c_void, *mut u8) -> i32,
}

/// `GraphicsCaptureSession.IsSupported()`.
fn ask_graphics_capture() -> bool {
    const CLASS: &str = "Windows.Graphics.Capture.GraphicsCaptureSession";
    const STATICS: GUID = GUID::from_u128(0x2224a540_5974_49aa_b232_0882536f4cb5);
    const MULTITHREADED: i32 = 1;
    let class: Vec<u16> = CLASS.encode_utf16().collect();
    let mut name = null_mut();
    let mut factory = null_mut();
    let mut supported = 0u8;
    // SAFETY: a thread é só desta função. Cada resultado é conferido antes do uso, e o que foi criado
    // é devolvido na ordem inversa. A interface pedida é a da tabela declarada acima.
    unsafe {
        if RoInitialize(MULTITHREADED) < 0 {
            return false;
        }
        if WindowsCreateString(class.as_ptr(), class.len() as u32, &mut name) >= 0 {
            if RoGetActivationFactory(name, &STATICS, &mut factory) >= 0 && !factory.is_null() {
                let table = &**factory.cast::<*const SessionStatics>();
                if (table.is_supported)(factory, &mut supported) < 0 {
                    supported = 0;
                }
                (table.release)(factory);
            }
            WindowsDeleteString(name);
        }
        RoUninitialize();
    }
    supported != 0
}
