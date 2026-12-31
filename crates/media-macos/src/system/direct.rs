//! A autorização local é para o monitor principal que a pessoa viu ao configurar
//! o par. O número do monitor pode ser reutilizado pelo sistema. Guardamos o UUID.

use std::ptr::NonNull;
use std::sync::mpsc::channel;
use std::time::Duration;

use block2::RcBlock;
use kkvm_media::{Closer, End, Outlet};
use objc2::AnyThread;
use objc2_core_foundation::{CFRetained, CFUUID};
use objc2_core_graphics::{
    CGDirectDisplayID, CGMainDisplayID, CGPreflightScreenCaptureAccess,
    CGRequestScreenCaptureAccess,
};
use objc2_foundation::{NSArray, NSError};
use objc2_screen_capture_kit::{SCContentFilter, SCShareableContent};

use super::share::Listener;
use super::{screens, spawn};
use crate::place::Place;

type Display = [u8; 16];

#[link(name = "ColorSync", kind = "framework")]
unsafe extern "C" {
    safe fn CGDisplayCreateUUIDFromDisplayID(id: CGDirectDisplayID) -> Option<NonNull<CFUUID>>;
}

fn uuid(id: CGDirectDisplayID) -> Option<Display> {
    let raw = CGDisplayCreateUUIDFromDisplayID(id)?;
    // SAFETY: a função Create entrega uma referência própria.
    let display = unsafe { CFRetained::from_raw(raw) };
    let b = display.uuid_bytes();
    let bytes = [
        b.byte0, b.byte1, b.byte2, b.byte3, b.byte4, b.byte5, b.byte6, b.byte7, b.byte8, b.byte9,
        b.byte10, b.byte11, b.byte12, b.byte13, b.byte14, b.byte15,
    ];
    (bytes != [0; 16]).then_some(bytes)
}

fn primary() -> Result<(CGDirectDisplayID, Display), End> {
    let id = CGMainDisplayID();
    let active = screens::active();
    if id == 0 || !active.contains(&id) {
        return Err(End::NoMonitor);
    }
    let display = uuid(id).ok_or(End::SourceGone)?;
    if active
        .into_iter()
        .any(|n| n != id && uuid(n) == Some(display))
    {
        return Err(End::SourceGone);
    }
    Ok((id, display))
}

pub(super) fn authorize(request_permission: bool) -> Result<Display, End> {
    let before = primary()?;
    if !CGPreflightScreenCaptureAccess() {
        if !request_permission {
            return Err(End::Denied);
        }
        CGRequestScreenCaptureAccess();
        if !CGPreflightScreenCaptureAccess() {
            return Err(End::Denied);
        }
        // A topologia pode ter mudado durante o diálogo do sistema.
        if primary()? != before {
            return Err(End::SourceGone);
        }
    }
    Ok(before.1)
}

pub(super) fn matches(display: Display, place: Place) -> bool {
    let id = CGMainDisplayID();
    id != 0 && uuid(id) == Some(display) && screens::matches(id, place)
}

pub(super) fn share(outlet: Outlet, display: Display) -> Closer {
    let listener = Listener::for_display(outlet, Some(display));
    let owner = listener.clone();
    if !spawn("kkvm-monitor", move || {
        if let Err(why) = open(&owner, display) {
            owner.finish(why);
        }
    }) {
        listener.finish(End::Failed);
    }
    Closer::new(move || listener.close())
}

fn open(listener: &Listener, display: Display) -> Result<(), End> {
    if listener.is_over() {
        return Err(End::Cancelled);
    }
    let (id, current) = primary()?;
    if current != display {
        return Err(End::SourceGone);
    }
    // Enumerar o conteúdo sem a permissão poderia abrir um diálogo.
    if !CGPreflightScreenCaptureAccess() {
        return Err(End::Denied);
    }
    let (tell, found) = channel();
    let done = RcBlock::new(
        move |content: *mut SCShareableContent, error: *mut NSError| {
            if !error.is_null() {
                let _ = tell.send(None);
                return;
            }
            // SAFETY: o conteúdo e os monitores valem durante a chamada.
            let monitors = unsafe { content.as_ref().map(|c| c.displays()) };
            let selected = monitors.and_then(|all| {
                all.to_vec().into_iter().find(|monitor| {
                    // SAFETY: o monitor veio da lista do sistema.
                    unsafe { monitor.displayID() == id }
                })
            });
            let _ = tell.send(selected);
        },
    );
    // SAFETY: o bloco leva apenas o número do monitor e o remetente do canal.
    unsafe { SCShareableContent::getShareableContentWithCompletionHandler(&done) };
    let monitor = found
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| End::Failed)?
        .ok_or(End::SourceGone)?;
    if primary()? != (id, display) {
        return Err(End::SourceGone);
    }
    if !CGPreflightScreenCaptureAccess() {
        return Err(End::Denied);
    }
    // SAFETY: o filtro cobre apenas o monitor conferido. A lista de exclusões é vazia.
    let filter = unsafe {
        SCContentFilter::initWithDisplay_excludingWindows(
            SCContentFilter::alloc(),
            &monitor,
            &NSArray::new(),
        )
    };
    // O próprio Listener recusa a captura se a sessão acabou enquanto a lista chegava.
    listener.begin(&filter);
    Ok(())
}
