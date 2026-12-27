//! O seletor do sistema, onde a pessoa escolhe o monitor.
//!
//! Ele é um só por processo, e quem o desenha é o Centro de Controle. O sistema não oferece como fechá-lo por
//! programa: depois de [`close`] ele pode continuar na tela até a pessoa escolher ou cancelar, mas a resposta
//! não chega a ninguém.

use std::ptr;
use std::sync::{Mutex, MutexGuard, PoisonError};

use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, ProtocolObject};
use objc2_screen_capture_kit::{
    SCContentSharingPicker, SCContentSharingPickerConfiguration, SCContentSharingPickerMode,
    SCShareableContentStyle,
};

use super::share::Listener;

/// Quem pediu o seletor por último. Só a fila principal muda isto.
static ASKING: Mutex<Option<Retained<Listener>>> = Mutex::new(None);

fn asking() -> MutexGuard<'static, Option<Retained<Listener>>> {
    ASKING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// O seletor existe a partir do macOS 14.
pub(super) fn exists() -> bool {
    AnyClass::get(c"SCContentSharingPicker").is_some()
}

/// Mostra o seletor, só com monitores. A resposta vai para `listener`.
pub(super) fn open(listener: Retained<Listener>) {
    DispatchQueue::main().exec_async(move || {
        let last = {
            // Com a trava, ou `close` vê este pedido, ou este pedido vê que já se desistiu dele.
            let mut asking = asking();
            if listener.is_closed() {
                return;
            }
            asking.replace(listener.clone())
        };
        // SAFETY: as chamadas são da fila principal, e o seletor não guarda nada além do que recebe aqui.
        unsafe {
            let picker = SCContentSharingPicker::sharedPicker();
            let options = SCContentSharingPickerConfiguration::new();
            options.setAllowedPickerModes(SCContentSharingPickerMode::SingleDisplay);
            options.setAllowsChangingSelectedContent(false);
            picker.setDefaultConfiguration(&options);
            // Sem limite de capturas. Com o limite de uma, o seletor não abre enquanto a anterior ainda para.
            picker.setMaximumStreamCount(None);
            if let Some(last) = last {
                picker.removeObserver(ProtocolObject::from_ref(&*last));
            }
            picker.addObserver(ProtocolObject::from_ref(&*listener));
            picker.setActive(true);
            picker.presentPickerUsingContentStyle(SCShareableContentStyle::Display);
        }
    });
}

/// Deixa de ouvir o seletor. Se outro pedido já o usa, ou ninguém, não faz nada.
pub(super) fn close(listener: &Retained<Listener>) {
    if !is_asking(listener) {
        return;
    }
    let listener = listener.clone();
    DispatchQueue::main().exec_async(move || {
        if !is_asking(&listener) {
            return;
        }
        *asking() = None;
        // SAFETY: as chamadas são da fila principal.
        unsafe {
            let picker = SCContentSharingPicker::sharedPicker();
            picker.removeObserver(ProtocolObject::from_ref(&*listener));
            picker.setActive(false);
        }
    });
}

fn is_asking(listener: &Listener) -> bool {
    asking()
        .as_ref()
        .is_some_and(|last| ptr::eq(&**last, listener))
}
