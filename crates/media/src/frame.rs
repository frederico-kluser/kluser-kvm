use std::sync::Arc;
use std::time::{Duration, Instant};

/// Um quadro comprimido.
#[derive(Clone, PartialEq, Eq)]
pub struct Coded {
    /// Se dá para decodificá-lo sem nenhum quadro anterior.
    pub key: bool,
    /// Em quem mostra, quando a tela foi capturada. Uma tela parada, comprimida de novo, conta como capturada de
    /// novo. Em quem assiste, quando o quadro chegou.
    pub at: Instant,
    /// H.264 em Annex B, com SPS e PPS antes de cada quadro que se decodifica sozinho, ou um quadro VP8.
    pub bytes: Arc<[u8]>,
}

/// Sem o conteúdo: um registro nunca leva pedaços da tela.
impl std::fmt::Debug for Coded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let key = if self.key { "sozinho" } else { "depende" };
        write!(f, "Coded({key}, {} bytes)", self.bytes.len())
    }
}

/// O que pedir ao codificador.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quality {
    /// Bits por segundo.
    pub bitrate: u32,
    /// Quadros por segundo, no máximo.
    pub rate: u32,
    /// Pixels por quadro, no máximo. Veja [`fit`].
    pub pixels: u32,
}

impl Quality {
    /// 1080p a 60 quadros por segundo.
    pub const FULL: Self = Self {
        bitrate: 12_000_000,
        rate: 60,
        pixels: 1_920 * 1_080,
    };

    /// Tempo mínimo entre dois quadros.
    pub fn interval(self) -> Duration {
        Duration::from_secs(1) / self.rate.max(1)
    }
}

/// Tamanho em que uma imagem de `width` × `height` é comprimida: a mesma proporção, no máximo `pixels` de
/// área, nunca maior que a original e com lados pares, como os codificadores exigem.
///
/// O limite é de área, e não de altura, para telas largas ou em pé continuarem legíveis.
pub fn fit(width: u32, height: u32, pixels: u32) -> (u32, u32) {
    let area = f64::from(width) * f64::from(height);
    let scale = (f64::from(pixels) / area).sqrt().min(1.0);
    let even = |side: u32| ((f64::from(side) * scale) as u32 & !1).max(2);
    (even(width), even(height))
}
