//! A sessão gráfica: se está na frente, destravada e sem interrupção.

use super::ffi;
use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2_app_kit::{
    NSWorkspace, NSWorkspaceSessionDidResignActiveNotification,
    NSWorkspaceWillPowerOffNotification, NSWorkspaceWillSleepNotification,
};
use objc2_core_foundation::{CFBoolean, CFDictionary, CFRetained, CFString, CFType};
use objc2_core_graphics::CGSessionCopyCurrentDictionary;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// Se existe sessão gráfica para este processo.
pub(crate) fn exists() -> bool {
    CGSessionCopyCurrentDictionary().is_some()
}

/// Se a sessão está na frente, com login feito e tela desbloqueada.
pub(crate) fn usable() -> bool {
    let Some(session) = CGSessionCopyCurrentDictionary() else {
        return false;
    };
    flag(&session, "kCGSSessionOnConsoleKey").unwrap_or(false)
        && flag(&session, "kCGSessionLoginDoneKey").unwrap_or(true)
        // Não documentada: ausente vale destravada. O bloqueio também liga a entrada segura.
        && !flag(&session, "CGSSessionScreenIsLocked").unwrap_or(false)
}

fn flag(session: &CFRetained<CFDictionary>, key: &'static str) -> Option<bool> {
    // SAFETY: o sistema documenta um dicionário de chaves em texto. O valor é conferido abaixo.
    let session = unsafe { session.cast_unchecked::<CFString, CFType>() };
    let value = session.get(&CFString::from_static_str(key))?;
    value.downcast_ref::<CFBoolean>().map(CFBoolean::as_bool)
}

/// Avisos de suspensão, troca de usuário e desligamento desde que o programa abriu.
static INTERRUPTIONS: AtomicU32 = AtomicU32::new(0);

/// Observadores registrados. Valem enquanto existirem.
pub(crate) struct Observers(Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>);

impl Observers {
    /// Passa a contar interrupções. Os avisos chegam pelo laço de eventos da thread principal.
    pub(crate) fn new(_main: MainThreadMarker) -> Self {
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        let count = RcBlock::new(|_| {
            INTERRUPTIONS.fetch_add(1, Relaxed);
        });
        // SAFETY: constantes exportadas pelo AppKit, válidas durante todo o processo.
        let names = unsafe {
            [
                NSWorkspaceWillSleepNotification,
                NSWorkspaceSessionDidResignActiveNotification,
                NSWorkspaceWillPowerOffNotification,
            ]
        };
        Self(
            names
                .into_iter()
                .map(|name| {
                    // SAFETY: sem objeto nem fila; o bloco só toca um atômico e pode rodar em
                    // qualquer thread.
                    unsafe {
                        center.addObserverForName_object_queue_usingBlock(
                            Some(name),
                            None,
                            None,
                            &count,
                        )
                    }
                })
                .collect(),
        )
    }
}

impl Drop for Observers {
    fn drop(&mut self) {
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        for observer in &self.0 {
            // SAFETY: é o objeto devolvido pelo registro.
            unsafe { center.removeObserver(observer.as_ref()) };
        }
    }
}

/// Um instante da sessão, para saber depois se ela foi interrompida.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Moment {
    interruptions: u32,
    asleep: u64,
}

impl Moment {
    /// Folga entre as duas leituras de relógio.
    const JITTER: u64 = 1_000_000_000;

    pub(crate) fn now() -> Self {
        Self {
            interruptions: INTERRUPTIONS.load(Relaxed),
            asleep: ffi::asleep(),
        }
    }

    /// Se houve interrupção desde então. O relógio cobre uma suspensão cujo aviso se perdeu.
    pub(crate) fn interrupted(self) -> bool {
        let now = Self::now();
        now.interruptions != self.interruptions
            || now.asleep.saturating_sub(self.asleep) > Self::JITTER
    }
}
