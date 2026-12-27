//! A thread principal: é ela que recebe o atalho global e os avisos da sessão.

use super::{ffi, hotkey, session};
use block2::RcBlock;
use kkvm_platform::Platform;
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSEvent, NSEventModifierFlags, NSEventType,
};
use objc2_core_foundation::{CFRunLoop, kCFRunLoopCommonModes};
use objc2_foundation::NSPoint;
use std::cell::Cell;
use std::panic::resume_unwind;

/// Roda `body` em outra thread, com a principal no laço de eventos do sistema.
pub(crate) fn run(body: impl FnOnce(Box<dyn Platform>) -> i32 + Send + 'static) -> i32 {
    let platform = Box::new(super::Mac::default());
    // Sem sessão gráfica não há laço a servir, e o AppKit encerraria o processo.
    let Some(main) = MainThreadMarker::new().filter(|_| session::exists()) else {
        return body(platform);
    };
    let app = NSApplication::sharedApplication(main);
    // Sem ícone no Dock, sem menu e sem nunca ficar em primeiro plano.
    app.setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
    hotkey::install(main);
    let observers = session::Observers::new(main);
    let worker = std::thread::spawn(move || {
        let _quit = Quit;
        // Quem usa a plataforma está no caminho de cada tecla.
        ffi::be_interactive();
        body(platform)
    });
    app.run();
    drop(observers);
    match worker.join() {
        Ok(code) => code,
        Err(panic) => resume_unwind(panic),
    }
}

/// Encerra o laço quando `body` termina, inclusive por pânico.
struct Quit;

impl Drop for Quit {
    fn drop(&mut self) {
        post(|main| {
            let app = NSApplication::sharedApplication(main);
            app.stop(None);
            // O pedido só é visto depois de um evento.
            let nudge = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
                NSEventType::ApplicationDefined,
                NSPoint::ZERO,
                NSEventModifierFlags::empty(),
                0.0,
                0,
                None,
                0,
                0,
                0,
            );
            if let Some(nudge) = nudge {
                app.postEvent_atStart(&nudge, true);
            }
        });
    }
}

/// Executa na thread principal, sem esperar.
pub(crate) fn post(job: impl FnOnce(MainThreadMarker) + Send + 'static) {
    let job = Cell::new(Some(job));
    let block = RcBlock::new(move || {
        if let (Some(job), Some(main)) = (job.take(), MainThreadMarker::new()) {
            job(main);
        }
    });
    let Some(main) = CFRunLoop::main() else {
        return;
    };
    // SAFETY: o modo é a constante do sistema. O bloco é copiado antes do retorno, só é executado
    // na thread principal e o que ele carrega é `Send`.
    unsafe { main.perform_block(kCFRunLoopCommonModes.map(|m| m.as_ref()), Some(&block)) };
    main.wake_up();
}
