//! Assistir: cada quadro vai para o processo, e a imagem dele fica na memória comum.

use std::io::{self, ErrorKind};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::time::Duration;

use kkvm_media::Reel;

use super::memory::Memory;
use crate::protocol::{Event, Order, receive, send};

/// Um decodificador que demora tanto travou. O primeiro quadro inclui abri-lo.
const PATIENCE: Duration = Duration::from_secs(5);

/// Decodifica até a imagem acabar. Um erro é o processo ter caído ou travado.
pub(super) fn run(mut link: UnixStream, memory: &Arc<Memory>, reel: &Reel) -> io::Result<()> {
    link.set_read_timeout(Some(PATIENCE))?;
    while let Some(frame) = reel.next() {
        let slot = memory.reserve().ok_or(ErrorKind::OutOfMemory)?;
        let order = Order::Open {
            slot: slot.index(),
            frame: frame.bytes,
        };
        send(&mut link, &order)?;
        match receive(&mut link)? {
            Event::Opened(image) => match slot.picture(image) {
                Some(picture) => reel.show(picture),
                None => reel.reject(),
            },
            Event::Rejected => reel.reject(),
            _ => return Err(ErrorKind::InvalidData.into()),
        }
    }
    Ok(())
}
