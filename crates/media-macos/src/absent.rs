//! O que responder onde não há macOS.

use kkvm_media::{Closer, End, Format, Outlet, Reel, Studio};

pub(crate) struct Absent;

impl Studio for Absent {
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
        drop(reel);
    }
}
