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

#[cfg(test)]
mod tests {
    use super::*;
    use kkvm_media::{Shared, Sharing, Watched, Watching};
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    fn now<T>(future: impl Future<Output = T>) -> Poll<T> {
        pin!(future).poll(&mut Context::from_waker(Waker::noop()))
    }

    #[test]
    fn responde_na_hora_que_nao_ha() {
        assert!(Absent.encodes().is_empty() && Absent.decodes().is_empty());
        let (sharing, outlet) = Sharing::new();
        let _closer = Absent.share(Format::H264, outlet);
        let ended = Poll::Ready(Shared::Ended(End::Unsupported));
        assert_eq!(now(sharing.next(true)), ended);
        assert!(!Absent.supports_direct_display());
        assert_eq!(Absent.primary_display(true), Err(End::Unsupported));
        let (sharing, outlet) = Sharing::new();
        let _direct = Absent.share_display(Format::H264, outlet, [1; 16]);
        assert_eq!(now(sharing.next(true)), ended);
        let (watching, reel) = Watching::new(|| {});
        Absent.watch(Format::H264, reel);
        assert_eq!(now(watching.next()), Poll::Ready(Watched::Failed));
    }
}
