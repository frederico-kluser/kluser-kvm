//! O que é do macOS.

mod awake;
mod capture;
mod decoder;
mod encoder;
mod image;
mod picker;
mod screens;
mod share;
#[cfg(test)]
mod tests;

use std::ffi::c_int;
use std::thread;

use kkvm_media::{Closer, End, Format, Outlet, Quality, Reel, Studio};

use encoder::Encoder;

/// Este computador.
pub(crate) struct Mac;

impl Studio for Mac {
    fn encodes(&self) -> Vec<Format> {
        let able = picker::exists() && Encoder::new((1_920, 1_080), Quality::FULL).is_some();
        Vec::from_iter(able.then_some(Format::H264))
    }

    fn decodes(&self) -> Vec<Format> {
        Vec::from_iter(decoder::sample().map(|_| Format::H264))
    }

    fn share(&self, format: Format, outlet: Outlet) -> Closer {
        if format != Format::H264 || !picker::exists() {
            outlet.end(End::Unsupported);
            return Closer::new(|| ());
        }
        share::share(outlet)
    }

    fn watch(&self, format: Format, reel: Reel) {
        // Se nada disto dá certo, o `Reel` some, e quem assiste fica sabendo.
        if format == Format::H264 {
            spawn("kkvm-assiste", move || decoder::run(&reel));
        }
    }
}

unsafe extern "C" {
    safe fn pthread_set_qos_class_self_np(class: c_int, priority: c_int) -> c_int;
}

/// Abre uma thread com a prioridade de quem atende a pessoa: demora aqui é imagem atrasada.
fn spawn(name: &str, body: impl FnOnce() + Send + 'static) -> bool {
    const USER_INTERACTIVE: c_int = 0x21;
    let body = move || {
        pthread_set_qos_class_self_np(USER_INTERACTIVE, 0);
        body();
    };
    thread::Builder::new().name(name.into()).spawn(body).is_ok()
}
