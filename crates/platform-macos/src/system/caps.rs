//! A trava de Caps Lock. Um evento de tecla aplicado não a muda: só o IOKit muda.

use super::ffi;
use objc2_core_foundation::{CFDictionary, CFRetained};
use objc2_io_kit::{
    IOHIDGetModifierLockState, IOHIDSetModifierLockState, IOObjectRelease, IOServiceClose,
    IOServiceGetMatchingService, IOServiceMatching, IOServiceOpen, io_connect_t,
    kIOHIDCapsLockState, kIOHIDParamConnectType, kIOMainPortDefault,
};

const SELECTOR: i32 = kIOHIDCapsLockState as i32;
const SUCCESS: i32 = 0;

/// Conexão com o sistema de entrada. Só lê e muda travas.
#[derive(Debug)]
pub(crate) struct CapsLock(io_connect_t);

impl CapsLock {
    pub(crate) fn open() -> Option<Self> {
        // SAFETY: o nome é um texto C estático.
        let matching = unsafe { IOServiceMatching(c"IOHIDSystem".as_ptr()) }?;
        // SAFETY: um dicionário mutável serve onde se pede um imutável.
        let matching = unsafe { CFRetained::cast_unchecked::<CFDictionary>(matching) };
        // SAFETY: a porta padrão é uma constante do sistema.
        let service = unsafe { IOServiceGetMatchingService(kIOMainPortDefault, Some(matching)) };
        if service == 0 {
            return None;
        }
        let mut connection = 0;
        // SAFETY: o serviço acabou de ser obtido e o destino é nosso.
        let status = unsafe {
            IOServiceOpen(
                service,
                ffi::this_task(),
                kIOHIDParamConnectType,
                &mut connection,
            )
        };
        IOObjectRelease(service);
        (status == SUCCESS).then_some(Self(connection))
    }

    pub(crate) fn get(&self) -> Option<bool> {
        let mut on = false;
        // SAFETY: a conexão está aberta e o destino é nosso.
        let status = unsafe { IOHIDGetModifierLockState(self.0, SELECTOR, &mut on) };
        (status == SUCCESS).then_some(on)
    }

    pub(crate) fn set(&self, on: bool) -> bool {
        IOHIDSetModifierLockState(self.0, SELECTOR, on) == SUCCESS
    }
}

impl Drop for CapsLock {
    fn drop(&mut self) {
        IOServiceClose(self.0);
    }
}
