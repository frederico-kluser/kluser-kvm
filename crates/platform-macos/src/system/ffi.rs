//! Chamadas públicas do sistema que a família `objc2` usada aqui não cobre.

use objc2_core_foundation::{CFBoolean, CFDictionary, CFString};
use std::ffi::{c_int, c_void};

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    safe fn AXIsProcessTrusted() -> u8;
    fn AXIsProcessTrustedWithOptions(options: Option<&CFDictionary>) -> u8;
    static kAXTrustedCheckOptionPrompt: &'static CFString;
}

/// Se este processo tem Acessibilidade. Não abre diálogo.
pub(crate) fn accessibility() -> bool {
    AXIsProcessTrusted() != 0
}

/// Abre o pedido de Acessibilidade do sistema, se ele ainda não foi respondido.
pub(crate) fn ask_accessibility() {
    // SAFETY: constante exportada pelo sistema, válida durante todo o processo.
    let prompt = unsafe { kAXTrustedCheckOptionPrompt };
    let options = CFDictionary::from_slices(&[prompt], &[CFBoolean::new(true)]);
    // SAFETY: a chave e o valor têm os tipos documentados e o dicionário vive durante a chamada.
    unsafe { AXIsProcessTrustedWithOptions(Some(options.as_opaque())) };
}

unsafe extern "C" {
    safe fn clock_gettime_nsec_np(clock: c_int) -> u64;
    safe fn pthread_set_qos_class_self_np(class: c_int, priority: c_int) -> c_int;
    static mach_task_self_: u32;
}

/// Este processo, como o núcleo do sistema o identifica.
pub(crate) fn this_task() -> u32 {
    // SAFETY: o sistema preenche o valor antes de `main` e não o muda.
    unsafe { mach_task_self_ }
}

/// Nanossegundos que o computador passou suspenso desde que ligou.
pub(crate) fn asleep() -> u64 {
    const MONOTONIC_RAW: c_int = 4;
    const UPTIME_RAW: c_int = 8;
    clock_gettime_nsec_np(MONOTONIC_RAW).saturating_sub(clock_gettime_nsec_np(UPTIME_RAW))
}

/// Dá a esta thread a prioridade de quem atende a pessoa: um tap lento atrasa o teclado inteiro.
pub(crate) fn be_interactive() {
    const USER_INTERACTIVE: c_int = 0x21;
    pthread_set_qos_class_self_np(USER_INTERACTIVE, 0);
}

/// Referência opaca do Carbon.
pub(crate) type Opaque = *mut c_void;

/// Identificação de um atalho global.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct HotKeyId {
    pub(crate) signature: u32,
    pub(crate) id: u32,
}

#[repr(C)]
pub(crate) struct EventType {
    pub(crate) class: u32,
    pub(crate) kind: u32,
}

pub(crate) type EventHandler =
    unsafe extern "C-unwind" fn(next: Opaque, event: Opaque, data: Opaque) -> i32;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C-unwind" {
    safe fn IsSecureEventInputEnabled() -> u8;
    pub(crate) safe fn GetEventDispatcherTarget() -> Opaque;
    pub(crate) fn InstallEventHandler(
        target: Opaque,
        handler: EventHandler,
        types: usize,
        list: *const EventType,
        data: Opaque,
        out: *mut Opaque,
    ) -> i32;
    pub(crate) fn RegisterEventHotKey(
        code: u32,
        modifiers: u32,
        id: HotKeyId,
        target: Opaque,
        options: u32,
        out: *mut Opaque,
    ) -> i32;
    pub(crate) fn UnregisterEventHotKey(hotkey: Opaque) -> i32;
    pub(crate) fn GetEventKind(event: Opaque) -> u32;
    pub(crate) fn GetEventParameter(
        event: Opaque,
        name: u32,
        kind: u32,
        actual_kind: *mut u32,
        size: usize,
        actual_size: *mut usize,
        out: Opaque,
    ) -> i32;
}

/// Se algum programa pediu entrada segura, como em um campo de senha.
pub(crate) fn secure_input() -> bool {
    IsSecureEventInputEnabled() != 0
}
