//! A parte que fala com o Windows.

mod capture;
mod converter;
mod decoder;
mod encoder;
mod gpu;
mod library;
mod media;
mod monitors;
mod pace;
mod picker;
mod share;
#[cfg(test)]
mod tests;
mod watch;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, OnceLock};
use std::thread::Builder;
use std::time::Duration;

use kkvm_media::{Closer, End, Format, Outlet, Reel, Studio};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};

use share::Line;

/// A captura, o codificador e o decodificador deste Windows.
pub struct System;

impl Studio for System {
    fn encodes(&self) -> Vec<Format> {
        offer(share::is_possible())
    }

    fn decodes(&self) -> Vec<Format> {
        offer(decoder::Decoder::software().is_ok())
    }

    fn share(&self, format: Format, outlet: Outlet) -> Closer {
        let (mut ending, closer) = prepare(outlet);
        if format != Format::H264 {
            ending.outlet.end(End::Unsupported);
        } else if !BUSY.swap(true, Ordering::AcqRel) {
            ending.picker = true;
            if let Some(worker) = worker() {
                // Se a thread acabou, o descarte avisa a falha. Nunca guardar
                // outra escolha para o fim de uma sessão em andamento.
                let _ = worker.try_send(ending);
            }
        }
        closer
    }

    fn watch(&self, format: Format, reel: Reel) {
        // Descartar o `Reel` antes do fim diz ao motor que o decodificador falhou.
        if format == Format::H264 {
            let work = move || watch::run(&reel);
            let _ = Builder::new().name("imagem".into()).spawn(work);
        }
    }
}

// O seletor cria recursos ligados à thread. Manter um único apartamento
// depois da primeira escolha, sem conservar a janela, o item ou a captura.
// Nunca há mais de um pedido, mesmo se a thread parar de responder.
static BUSY: AtomicBool = AtomicBool::new(false);

fn worker() -> Option<&'static SyncSender<Ending>> {
    static SENDER: OnceLock<Option<SyncSender<Ending>>> = OnceLock::new();
    SENDER
        .get_or_init(|| {
            let (tx, rx) = sync_channel::<Ending>(1);
            Builder::new()
                .name("tela".into())
                .spawn(move || {
                    know_dpi();
                    if !library::start_com() {
                        return;
                    }
                    let Ok(_apartment) = library::Apartment::enter() else {
                        return;
                    };
                    while capture::dispatch() {
                        match rx.recv_timeout(Duration::from_millis(100)) {
                            Ok(ending) => {
                                if !ending.line.is_stopped()
                                    && let Err(why) = share::show(&ending.outlet, &ending.line)
                                {
                                    ending.outlet.end(why);
                                }
                            }
                            Err(RecvTimeoutError::Timeout) => continue,
                            Err(RecvTimeoutError::Disconnected) => break,
                        }
                    }
                })
                .ok()?;
            Some(tx)
        })
        .as_ref()
}

fn prepare(outlet: Outlet) -> (Ending, Closer) {
    let line = Arc::new(Line::default());
    let ending = Ending {
        outlet: outlet.clone(),
        line: Arc::clone(&line),
        picker: false,
    };
    let closer = Closer::new(move || {
        outlet.end(End::Cancelled);
        line.stop();
    });
    (ending, closer)
}

/// Nos ensaios, uma captura que já tem a fonte dispensa o seletor.
#[cfg(test)]
fn start(
    outlet: Outlet,
    work: impl FnOnce(&Outlet, &Line) -> Result<(), End> + Send + 'static,
) -> Closer {
    let (ending, closer) = prepare(outlet);
    let work = move || {
        know_dpi();
        if let Err(why) = work(&ending.outlet, &ending.line) {
            ending.outlet.end(why);
        }
    };
    // Se a thread não nasce, `ending` some aqui mesmo e diz que falhou.
    let _ = Builder::new().name("tela".into()).spawn(work);
    closer
}

/// O fim de quem mostra, também se a thread entra em pânico.
struct Ending {
    outlet: Outlet,
    line: Arc<Line>,
    picker: bool,
}

impl Drop for Ending {
    fn drop(&mut self) {
        // Só o primeiro motivo vale: isto não faz nada depois de um fim normal.
        self.outlet.end(End::Failed);
        if self.picker {
            BUSY.store(false, Ordering::Release);
        }
        self.line.finish();
    }
}

/// Os formatos que o Windows tem: só H.264, e nem todo Windows o tem.
fn offer(has_h264: bool) -> Vec<Format> {
    has_h264.then_some(Format::H264).into_iter().collect()
}

/// Faz esta thread ver os monitores em pixels de verdade, como o adaptador de entrada.
fn know_dpi() {
    // SAFETY: só muda como esta thread mede as telas.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}
