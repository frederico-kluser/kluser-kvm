//! Atalho global da tecla de saída. É o segundo caminho: continua valendo quando o tap morre ou quando
//! um campo de senha esconde o teclado dele.

use super::{ffi, main_loop};
use crate::exit_key::combinations;
use kkvm_platform::{DeviceError, Phase};
use objc2::MainThreadMarker;
use std::cell::RefCell;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, PoisonError, mpsc};
use std::time::Duration;

const fn four(code: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*code)
}

const SIGNATURE: u32 = four(b"kkvm");
const PRESSED: u32 = 5;
const RELEASED: u32 = 6;

type Notify = Box<dyn Fn(Phase) + Send>;

/// Quem ouve o atalho no momento, com o número do registro.
static LISTENER: Mutex<Option<(u32, Notify)>> = Mutex::new(None);

fn listener() -> MutexGuard<'static, Option<(u32, Notify)>> {
    LISTENER.lock().unwrap_or_else(PoisonError::into_inner)
}

thread_local! {
    /// Referências do sistema. Só a thread principal mexe nelas.
    static REGISTERED: RefCell<Vec<(u32, ffi::Opaque)>> = const { RefCell::new(Vec::new()) };
}

/// Instala o tratador, uma vez por processo.
pub(crate) fn install(_main: MainThreadMarker) {
    let kinds = [PRESSED, RELEASED].map(|kind| ffi::EventType {
        class: four(b"keyb"),
        kind,
    });
    // SAFETY: o tratador é uma função estática, a lista vive durante a chamada e estamos na thread
    // principal, como o Carbon exige.
    unsafe {
        ffi::InstallEventHandler(
            ffi::GetEventDispatcherTarget(),
            fired,
            kinds.len(),
            kinds.as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
    }
}

unsafe extern "C-unwind" fn fired(_: ffi::Opaque, event: ffi::Opaque, _: ffi::Opaque) -> i32 {
    const NOT_HANDLED: i32 = -9874;
    let mut id = ffi::HotKeyId::default();
    // SAFETY: o evento é o que o sistema acabou de entregar, e o destino tem o tamanho informado.
    let (status, kind) = unsafe {
        let status = ffi::GetEventParameter(
            event,
            four(b"----"),
            four(b"hkid"),
            std::ptr::null_mut(),
            size_of_val(&id),
            std::ptr::null_mut(),
            (&raw mut id).cast(),
        );
        (status, ffi::GetEventKind(event))
    };
    let phase = match kind {
        PRESSED => Phase::Down,
        RELEASED => Phase::Up,
        _ => return NOT_HANDLED,
    };
    match &*listener() {
        // Um aviso atrasado de um registro anterior não vale para o atual.
        Some((number, notify)) if status == 0 && id.signature == SIGNATURE && id.id == *number => {
            notify(phase);
            0
        }
        _ => NOT_HANDLED,
    }
}

/// Atalho registrado. Sai do ar ao ser descartado.
#[derive(Debug)]
pub(crate) struct HotKey(u32);

impl HotKey {
    /// Quanto esperar pela thread principal.
    const WAIT: Duration = Duration::from_secs(2);

    /// Registra a tecla com qualquer combinação de modificadores. `notify` roda na thread
    /// principal.
    pub(crate) fn register(
        code: u16,
        notify: impl Fn(Phase) + Send + 'static,
    ) -> Result<Self, DeviceError> {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let number = NEXT.fetch_add(1, Relaxed);
        *listener() = Some((number, Box::new(notify)));
        // Se algo falhar daqui em diante, o que já foi registrado sai junto.
        let hotkey = Self(number);
        let (done, wait) = mpsc::sync_channel(1);
        main_loop::post(move |_| {
            let complete = combinations().into_iter().all(|modifiers| {
                let id = ffi::HotKeyId {
                    signature: SIGNATURE,
                    id: number,
                };
                let mut reference = std::ptr::null_mut();
                // SAFETY: estamos na thread principal e o destino é um ponteiro nosso.
                let status = unsafe {
                    ffi::RegisterEventHotKey(
                        u32::from(code),
                        modifiers,
                        id,
                        ffi::GetEventDispatcherTarget(),
                        0,
                        &mut reference,
                    )
                };
                if status == 0 {
                    REGISTERED.with_borrow_mut(|all| all.push((number, reference)));
                }
                status == 0
            });
            let _ = done.send(complete);
        });
        match wait.recv_timeout(Self::WAIT) {
            Ok(true) => Ok(hotkey),
            _ => Err(DeviceError::Partial),
        }
    }
}

impl Drop for HotKey {
    fn drop(&mut self) {
        let number = self.0;
        let mut current = listener();
        if current.as_ref().is_some_and(|(n, _)| *n == number) {
            *current = None;
        }
        drop(current);
        main_loop::post(move |_| {
            REGISTERED.with_borrow_mut(|all| {
                all.retain(|(n, reference)| {
                    if *n == number {
                        // SAFETY: a referência veio do registro e só é usada aqui, uma vez.
                        unsafe { ffi::UnregisterEventHotKey(*reference) };
                    }
                    *n != number
                });
            });
        });
    }
}
