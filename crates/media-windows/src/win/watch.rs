//! Quem assiste: de cada quadro à imagem dele.

use kkvm_media::{Picture, Reel};
use windows::core::Result;

use super::decoder::Decoder;
use super::gpu::Gpu;
use crate::{annexb, proof};

/// Quadros que a placa abre com o processador ao lado, conferindo.
const CHECKED: u32 = 4;
/// Quadros que deveriam abrir sozinhos e não abriram, seguidos. Depois deles o decodificador é que não funciona.
const FAILURES: u32 = 3;

/// Abre quadros até a imagem acabar. Descartar o que sobra diz ao motor que o decodificador parou.
pub fn run(reel: &Reel) {
    let Ok(mut eyes) = Eyes::open() else {
        return;
    };
    let mut failures = 0;
    while let Some(frame) = reel.next() {
        // A imagem de um quadro é entregue antes de pedir o seguinte.
        match eyes.look(&frame.bytes) {
            Some(picture) => {
                failures = 0;
                reel.show(picture);
            }
            None => {
                failures += u32::from(frame.key);
                if failures == FAILURES {
                    return;
                }
                reel.reject();
            }
        }
    }
}

/// O decodificador em uso.
pub struct Eyes {
    main: Decoder,
    /// O do processador, enquanto o da placa ainda não provou que abre igual, e quantos quadros faltam.
    check: Option<(Decoder, u32)>,
}

impl Eyes {
    /// O da placa, com o do processador ao lado, ou só o do processador.
    fn open() -> Result<Self> {
        let software = Decoder::software()?;
        let card = Gpu::open().ok().filter(|gpu| !gpu.is_software);
        Ok(match card.map(Decoder::hardware) {
            Some(Ok(hardware)) => Self::new(hardware, Some(software)),
            _ => Self::new(software, None),
        })
    }

    pub fn new(main: Decoder, check: Option<Decoder>) -> Self {
        Self {
            main,
            check: check.map(|decoder| (decoder, CHECKED)),
        }
    }

    #[cfg(test)]
    pub fn is_checking(&self) -> bool {
        self.check.is_some()
    }

    /// Faz o decodificador falhar daqui em diante, como o de uma placa que caiu.
    #[cfg(test)]
    pub fn hurt(&self) {
        self.main.hurt();
    }

    /// A imagem de um quadro, se ele abre.
    pub fn look(&mut self, bytes: &[u8]) -> Option<Picture> {
        let seen = self.main.open(bytes);
        self.accept(bytes, seen)
    }

    /// Um quadro independente pode ser o primeiro a revelar um decodificador mudo.
    /// Tenta uma única vez com outro, inclusive quando o primeiro já era por software.
    pub(super) fn accept(
        &mut self,
        bytes: &[u8],
        seen: Result<Option<Picture>>,
    ) -> Option<Picture> {
        let Some((mut software, left)) = self.check.take() else {
            let is_lost = match &seen {
                Ok(Some(_)) => false,
                Ok(None) => annexb::independent(bytes),
                Err(_) => true,
            };
            if !is_lost {
                return seen.ok().flatten();
            }
            // Um novo no lugar dele já tenta este quadro, que pode abrir sozinho. Se não abre, o próximo abre.
            self.main = Decoder::software().ok()?;
            return self.main.open(bytes).ok().flatten();
        };
        let expected = software.open(bytes).ok().flatten();
        let agrees = match (&seen, &expected) {
            (Ok(Some(one)), Some(other)) => proof::is_same(one, other),
            (Ok(None), None) => true,
            _ => false,
        };
        if !agrees {
            self.main = software;
        } else if left > 1 {
            self.check = Some((software, left - 1));
        }
        expected
    }
}
