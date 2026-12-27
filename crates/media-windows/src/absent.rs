//! O que responder fora do Windows.

use kkvm_media::{Closer, End, Format, Outlet, Reel, Studio};

/// Um computador sem captura, codificador nem decodificador.
pub struct System;

impl Studio for System {
    fn encodes(&self) -> Vec<Format> {
        Vec::new()
    }

    fn decodes(&self) -> Vec<Format> {
        Vec::new()
    }

    fn share(&self, _: Format, outlet: Outlet) -> Closer {
        outlet.end(End::Unsupported);
        Closer::new(|| {})
    }

    fn watch(&self, _: Format, reel: Reel) {
        // Descartar antes do fim diz ao motor que não há quem decodifique.
        drop(reel);
    }
}
