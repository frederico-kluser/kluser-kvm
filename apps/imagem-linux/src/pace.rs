//! Quanto pedir a um codificador.

use kkvm_media::Quality;

/// A cadência dita a todo codificador. Ela só entra na conta de bits, e assim mudar a de verdade não o reabre.
pub const NOMINAL: u32 = 60;

/// Em uma queda brusca de banda, gastar a mesma taxa em menos quadros mantém legíveis
/// as mudanças pequenas. Em 720p ou mais, reservamos até 62.500 bits por quadro, a
/// parte de cada uma das quatro atualizações por segundo a 250 kbit/s. Uma fonte
/// pequena precisa de menos. A área e a taxa em bits continuam as pedidas pela rede.
pub fn readable(mut quality: Quality, size: (u32, u32)) -> Quality {
    let pixels = size.0.saturating_mul(size.1).min(quality.pixels);
    let per_frame = pixels.div_ceil(16).clamp(1, 62_500);
    quality.rate = quality.rate.min((quality.bitrate / per_frame).max(4));
    quality
}

/// Bits por segundo para um codificador que divide a taxa por [`NOMINAL`] quadros. Com menos quadros por
/// segundo do que isso, cada um pode levar mais.
pub fn nominal(quality: Quality) -> u32 {
    let bits = u64::from(quality.bitrate) * u64::from(NOMINAL);
    let rate = u64::from(quality.rate.clamp(1, NOMINAL));
    u32::try_from(bits / rate).unwrap_or(u32::MAX)
}

/// Se vale mudar já a taxa de um codificador que, para isso, recomeça com um quadro inteiro.
///
/// Esse quadro pesa como vários. Então uma diferença pequena espera o próximo quadro inteiro que alguém pedir,
/// menos uma queda, que seria a rede sem lugar para o que ele manda.
pub fn is_worth(now: u32, wanted: u32) -> bool {
    let (now, wanted) = (u64::from(now), u64::from(wanted));
    wanted * 4 < now * 3 || wanted > now * 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn so_a_cadencia_cede_para_cada_quadro_caber() {
        let full = (1_920, 1_080);
        assert_eq!(readable(Quality::FULL, full), Quality::FULL);
        let low = Quality {
            pixels: 1_600 * 900,
            rate: 30,
            bitrate: 250_000,
        };
        assert_eq!(readable(low, full), Quality { rate: 4, ..low });
        assert_eq!(readable(low, (640, 360)).rate, 17);
        let small = Quality {
            pixels: 320 * 180,
            ..low
        };
        assert_eq!(readable(small, full), small);
        let slow = Quality { rate: 2, ..low };
        assert_eq!(readable(slow, full), slow);
    }

    #[test]
    fn cada_quadro_leva_a_parte_dele() {
        let quality = |bitrate, rate| Quality {
            bitrate,
            rate,
            pixels: 1,
        };
        assert_eq!(nominal(quality(8_000_000, 60)), 8_000_000);
        assert_eq!(nominal(quality(8_000_000, 30)), 16_000_000);
        // Uma cadência maior que a nominal ou nula não tira a conta do lugar.
        assert_eq!(nominal(quality(8_000_000, 144)), 8_000_000);
        assert_eq!(nominal(quality(100, 0)), 6_000);
        assert_eq!(nominal(quality(u32::MAX, 1)), u32::MAX);
    }

    #[test]
    fn so_uma_mudanca_grande_vale_um_quadro_inteiro() {
        assert!(!is_worth(8_000, 8_000));
        assert!(!is_worth(8_000, 6_000));
        assert!(is_worth(8_000, 5_999));
        assert!(!is_worth(8_000, 16_000));
        assert!(is_worth(8_000, 16_001));
        assert!(is_worth(u32::MAX, 1) && !is_worth(u32::MAX, u32::MAX));
    }
}
