//! Os lugares das imagens, em memória que os dois processos enxergam.

use std::fs::File;
use std::io;
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use kkvm_media::{Picture, Plane, Planes};
use memmap2::Mmap;
use rustix::fs::{MemfdFlags, SealFlags, fcntl_add_seals, memfd_create};

use crate::protocol::Image;
use crate::slots::{COUNT, SIZE, plan};

/// A memória e quais lugares têm uma imagem que alguém ainda pode olhar.
pub(super) struct Memory {
    map: Mmap,
    busy: Mutex<[bool; COUNT]>,
}

impl Memory {
    /// Cria a memória e a saída padrão do processo, por onde ele a recebe.
    pub(super) fn new() -> io::Result<(Arc<Self>, Stdio)> {
        let flags = MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING;
        let file = File::from(memfd_create("kluser-kvm-imagem", flags)?);
        file.set_len((COUNT * SIZE) as u64)?;
        // Se alguém pudesse encolhê-la, ler o que sumiu derrubaria a janela.
        fcntl_add_seals(&file, SealFlags::SHRINK | SealFlags::GROW | SealFlags::SEAL)?;
        // SAFETY: o tamanho está selado. O processo da imagem só escreve em um lugar entre o pedido e a resposta
        // dele, e nesse tempo ninguém deste lado olha para esse lugar: `Slot` o reserva.
        let map = unsafe { Mmap::map(&file)? };
        let memory = Self {
            map,
            busy: Mutex::new([false; COUNT]),
        };
        Ok((Arc::new(memory), file.into()))
    }

    fn busy(&self) -> MutexGuard<'_, [bool; COUNT]> {
        self.busy.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reserva um lugar. Há sempre um, porque [`Slot::picture`] devolve o último.
    pub(super) fn reserve(self: &Arc<Self>) -> Option<Slot> {
        let mut busy = self.busy();
        let index = busy.iter().position(|busy| !busy)?;
        busy[index] = true;
        Some(Slot {
            memory: self.clone(),
            index,
        })
    }
}

/// Um lugar reservado. Descartar o libera.
pub(super) struct Slot {
    memory: Arc<Memory>,
    index: usize,
}

impl Slot {
    /// O número dele na conversa.
    pub(super) fn index(&self) -> u8 {
        self.index as u8
    }

    /// A imagem que o processo deixou aqui. `None` se ela não caberia.
    pub(super) fn picture(self, image: Image) -> Option<Picture> {
        let Image {
            width,
            height,
            layout,
            colors,
        } = image;
        let parts = plan(layout, width, height)?;
        let planes = parts.into_iter().enumerate().map(|(plane, (start, row))| {
            let (_, rows) = layout.size(plane, width, height);
            (start, start + row * rows, row)
        });
        let lent = Lent {
            planes: planes.collect(),
            slot: self,
        };
        let last = lent.slot.memory.busy().iter().all(|busy| *busy);
        let planes: Arc<dyn Planes> = match last {
            // Quem desenha guarda imagens demais. Uma cópia deixa este lugar livre para a próxima.
            true => Arc::new(lent.copy()),
            false => Arc::new(lent),
        };
        Some(Picture {
            width,
            height,
            layout,
            colors,
            planes,
        })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.memory.busy()[self.index] = false;
    }
}

/// Uma imagem que continua onde foi decodificada.
struct Lent {
    /// Começo, fim e bytes por linha de cada plano.
    planes: Vec<(usize, usize, usize)>,
    slot: Slot,
}

impl Lent {
    fn copy(&self) -> Vec<(Vec<u8>, usize)> {
        let plane = |index| {
            let Plane { bytes, stride } = self.plane(index);
            (bytes.to_vec(), stride)
        };
        (0..self.planes.len()).map(plane).collect()
    }
}

impl Planes for Lent {
    fn plane(&self, index: usize) -> Plane<'_> {
        let (start, end, stride) = self.planes[index];
        let base = self.slot.index * SIZE;
        Plane {
            bytes: &self.slot.memory.map[base + start..base + end],
            stride,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kkvm_media::{Colors, Layout, Matrix};

    const IMAGE: Image = Image {
        width: 64,
        height: 32,
        layout: Layout::Nv12,
        colors: Colors {
            matrix: Matrix::Bt709,
            full: false,
        },
    };

    #[test]
    fn o_lugar_so_volta_quando_a_imagem_some() {
        let (memory, _output) = Memory::new().unwrap();
        let first = memory.reserve().unwrap();
        assert_eq!(first.index(), 0);
        let picture = first.picture(IMAGE).unwrap();
        // A janela ainda desenha a primeira.
        let copy = picture.clone();
        drop(picture);
        assert_eq!(memory.reserve().unwrap().index(), 1);
        drop(copy);
        assert_eq!(memory.reserve().unwrap().index(), 0);
    }

    #[test]
    fn sempre_sobra_um_lugar_por_mais_imagens_que_alguem_guarde() {
        let (memory, _output) = Memory::new().unwrap();
        let kept: Vec<_> = (0..3 * COUNT)
            .map(|_| memory.reserve().unwrap().picture(IMAGE).unwrap())
            .collect();
        assert_eq!(kept.len(), 3 * COUNT);
        let free = memory.busy().iter().filter(|busy| !**busy).count();
        assert_eq!(free, 1);
        drop(kept);
        assert_eq!(*memory.busy(), [false; COUNT]);
    }

    #[test]
    fn uma_imagem_que_nao_cabe_e_recusada() {
        let (memory, _output) = Memory::new().unwrap();
        let huge = Image {
            width: 8_000,
            height: 8_000,
            ..IMAGE
        };
        assert!(memory.reserve().unwrap().picture(huge).is_none());
        assert_eq!(*memory.busy(), [false; COUNT]);
    }
}
