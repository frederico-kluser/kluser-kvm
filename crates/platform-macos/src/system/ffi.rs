//! Chamadas públicas do sistema que a família `objc2` usada aqui não cobre.

use objc2_core_foundation::{CFBoolean, CFDictionary, CFString};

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
