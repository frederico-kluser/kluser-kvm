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
pub(super) mod process;
mod share;
#[cfg(test)]
mod tests;
mod watch;

#[cfg(test)]
use std::sync::Arc;
use std::thread::Builder;

use kkvm_media::{Closer, End, Format, Outlet, Reel, Studio};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};

#[cfg(test)]
use share::Line;

/// A captura, o codificador e o decodificador deste Windows.
pub struct System;

impl Studio for System {
    fn encodes(&self) -> Vec<Format> {
        offer(process::program().is_some() && share::is_possible())
    }

    fn decodes(&self) -> Vec<Format> {
        offer(decoder::Decoder::software().is_ok())
    }

    fn share(&self, format: Format, outlet: Outlet) -> Closer {
        if format != Format::H264 {
            outlet.end(End::Unsupported);
            return Closer::new(|| {});
        }
        process::start(outlet)
    }

    fn watch(&self, format: Format, reel: Reel) {
        // Descartar o `Reel` antes do fim diz ao motor que o decodificador falhou.
        if format == Format::H264 {
            let work = move || watch::run(&reel);
            let _ = Builder::new().name("imagem".into()).spawn(work);
        }
    }
}

/// Faz `work` em outra thread, que acaba quando o que volta é descartado.
#[cfg(test)]
fn start(
    outlet: Outlet,
    work: impl FnOnce(&Outlet, &Line) -> Result<(), End> + Send + 'static,
) -> Closer {
    let line = Arc::new(Line::default());
    let ending = Ending {
        outlet: outlet.clone(),
        line: Arc::clone(&line),
    };
    let work = move || {
        know_dpi();
        if let Err(why) = work(&ending.outlet, &ending.line) {
            ending.outlet.end(why);
        }
    };
    // Se a thread não nasce, `ending` some aqui mesmo e diz que falhou.
    let _ = Builder::new().name("tela".into()).spawn(work);
    Closer::new(move || {
        outlet.end(End::Cancelled);
        line.stop();
    })
}

/// O fim de quem mostra, também se a thread entra em pânico.
#[cfg(test)]
struct Ending {
    outlet: Outlet,
    line: Arc<Line>,
}

#[cfg(test)]
impl Drop for Ending {
    fn drop(&mut self) {
        // Só o primeiro motivo vale: isto não faz nada depois de um fim normal.
        self.outlet.end(End::Failed);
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
