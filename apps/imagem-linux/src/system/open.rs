//! O decodificador recebe só quadros completos e o índice de um lugar livre.

use std::fs::File;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;

use kkvm_media::Format;
use kkvm_media_linux::protocol::{Event, Order, send};
use kkvm_media_linux::slots::{COUNT, SIZE};
use memmap2::{MmapMut, MmapOptions};
use rustix::fs::{SealFlags, fcntl_get_seals};

use super::decoder::Opener;
use super::listen;

fn shared() -> Option<Vec<MmapMut>> {
    let file = File::from(std::io::stdout().as_fd().try_clone_to_owned().ok()?);
    let seals = fcntl_get_seals(&file).ok()?;
    if !seals.contains(SealFlags::SHRINK | SealFlags::GROW)
        || file.metadata().ok()?.len() != (COUNT * SIZE) as u64
    {
        return None;
    }
    // SAFETY: o arquivo tem tamanho fixo e selado. A janela reserva o lugar antes de pedir a
    // abertura, só o lê depois da resposta e só o devolve depois da última leitura.
    // Mapas independentes para não tomar emprestado um lugar que a janela ainda lê.
    (0..COUNT)
        .map(|n| {
            let mut options = MmapOptions::new();
            options.offset((n * SIZE) as u64).len(SIZE);
            // SAFETY: cada mapa cobre um intervalo disjunto do arquivo selado acima.
            unsafe { options.map_mut(&file) }.ok()
        })
        .collect()
}

pub(super) fn run(mut link: UnixStream, format: Format) {
    let (Some(mut map), Ok(orders)) = (shared(), link.try_clone()) else {
        return;
    };
    let (tell, hear) = std::sync::mpsc::sync_channel(1);
    listen(orders, move |order| {
        if tell.try_send(order).is_err() {
            super::end_now();
        }
    });
    if gst::init().is_err() {
        return;
    }
    let mut opener = Opener::new(format);
    while let Ok(Order::Open { slot, frame }) = hear.recv() {
        let Some(place) = map.get_mut(usize::from(slot)) else {
            return;
        };
        let event = match opener.decode(&frame, place) {
            Some(image) => Event::Opened(image),
            None if opener.is_exhausted() => return,
            None => Event::Rejected,
        };
        if send(&mut link, &event).is_err() {
            return;
        }
    }
}
