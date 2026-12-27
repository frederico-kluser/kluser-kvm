//! O computador fica acordado enquanto mostra a tela.

use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2_foundation::{NSActivityOptions, NSProcessInfo, ns_string};

/// Quem mostra a tela costuma estar longe dela, com este programa escondido. Sem isto o sistema atrasaria o
/// processo e, depois de um tempo sem uso, apagaria a tela, o que encerra a captura.
pub(super) struct Awake(Retained<ProtocolObject<dyn NSObjectProtocol>>);

// SAFETY: o pedido só é guardado para ser devolvido, e o sistema o aceita de volta em qualquer thread.
unsafe impl Send for Awake {}

impl Awake {
    pub(super) fn new() -> Self {
        let options =
            NSActivityOptions::UserInteractive | NSActivityOptions::IdleDisplaySleepDisabled;
        let reason = ns_string!("Mostrando a tela a outro computador");
        Self(NSProcessInfo::processInfo().beginActivityWithOptions_reason(options, reason))
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        // SAFETY: o pedido veio de `new`, e só é devolvido uma vez.
        unsafe { NSProcessInfo::processInfo().endActivity(&self.0) };
    }
}
