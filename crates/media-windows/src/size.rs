//! Tamanho do quadro que sai de uma imagem.

use kkvm_media::fit;

/// Todo codificador aceita este lado. Só uma janela minúscula é menor, e fica esticada.
const SMALLEST: u32 = 64;
/// O nível 4.2 do H.264 vai até 4208 pixels de lado, e muitas placas só até 4096. Só uma janela muito larga e baixa
/// passa disto sem passar do limite de pixels.
const LARGEST: u32 = 4_096;

/// O tamanho do quadro, com as proporções da imagem e no máximo `pixels` pixels.
pub fn frame((width, height): (u32, u32), pixels: u32) -> (u32, u32) {
    let longest = u64::from(width.max(height).max(LARGEST));
    let area = u64::from(width) * u64::from(height);
    let room = area * u64::from(LARGEST).pow(2) / longest.pow(2);
    let (width, height) = fit(width, height, room.min(u64::from(pixels)) as u32);
    (
        width.clamp(SMALLEST, LARGEST),
        height.clamp(SMALLEST, LARGEST),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL_HD: u32 = 1_920 * 1_080;

    #[test]
    fn telas_comuns_so_mudam_pelo_limite_de_pixels() {
        for size in [
            (1920, 1080),
            (1080, 1920),
            (2560, 1440),
            (5120, 1440),
            (1366, 768),
            (333, 221),
        ] {
            assert_eq!(frame(size, FULL_HD), fit(size.0, size.1, FULL_HD));
            assert_eq!(frame(size, 640 * 360), fit(size.0, size.1, 640 * 360));
        }
    }

    #[test]
    fn todo_quadro_cabe_no_nivel_e_nos_codificadores() {
        let sides = [1, 2, 31, 63, 64, 65, 500, 1080, 4095, 4097, 7680, 16_384];
        for size in sides.iter().flat_map(|w| sides.map(|h| (*w, h))) {
            for pixels in [640 * 360, FULL_HD] {
                let (width, height) = frame(size, pixels);
                assert!((64..=4_096).contains(&width), "{size:?}: {width}");
                assert!((64..=4_096).contains(&height), "{size:?}: {height}");
                assert!(width % 2 == 0 && height % 2 == 0, "{size:?}");
                // O nível 4.2 aceita 8704 blocos de 16 × 16.
                assert!(width.div_ceil(16) * height.div_ceil(16) <= 8_704);
            }
        }
    }

    #[test]
    fn uma_faixa_larga_encolhe_sem_se_deformar() {
        assert_eq!(frame((7_680, 260), FULL_HD), (4_094, 138));
        assert_eq!(frame((5_000, 414), FULL_HD), (4_094, 338));
        assert_eq!(frame((414, 5_000), FULL_HD), (338, 4_094));
    }
}
