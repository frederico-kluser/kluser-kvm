//! Impede que o macOS desacelere este processo, que não tem janela, enquanto a entrada passa por ele.

use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};

pub(crate) struct Awake(Retained<ProtocolObject<dyn NSObjectProtocol>>);

// SAFETY: o objeto só é guardado e devolvido em `endActivity:`, que aceita qualquer thread.
unsafe impl Send for Awake {}

impl Awake {
    /// O computador continua livre para dormir.
    pub(crate) fn new() -> Self {
        let options = NSActivityOptions::UserInitiatedAllowingIdleSystemSleep
            | NSActivityOptions::LatencyCritical;
        let reason = NSString::from_str("Teclado e mouse em uso por outro computador");
        Self(NSProcessInfo::processInfo().beginActivityWithOptions_reason(options, &reason))
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        // SAFETY: é o objeto devolvido no início da atividade.
        unsafe { NSProcessInfo::processInfo().endActivity(&self.0) };
    }
}
