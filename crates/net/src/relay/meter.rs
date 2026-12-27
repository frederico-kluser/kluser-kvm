//! O teto que um relay impõe a quem envia.

use std::time::Instant;

/// Folga para uma rajada, em segundos de envio no teto.
const DEPTH: f64 = 0.1;

/// Pacotes por segundo guardados para as teclas, o movimento e as confirmações.
const INPUT_PACKETS: u32 = 1_500;

/// Tamanho típico de um pacote de imagem. Menos do que o maior, porque o último de cada quadro é menor.
const IMAGE_PACKET: u32 = 1_100;

/// Vazão da imagem em um caminho com este teto, em bits por segundo.
///
/// Sobra um quinto para as outras vias e para o que a pilha acrescenta.
pub(crate) fn image_limit(bits_per_second: u32, packets_per_second: u32) -> u32 {
    let packets = packets_per_second
        .saturating_sub(INPUT_PACKETS)
        .max(packets_per_second / 4);
    let by_packets = packets.saturating_mul(IMAGE_PACKET * 8);
    (bits_per_second / 5 * 4).min(by_packets)
}

/// Se é um pacote de imagem. O retorno de quem assiste não é: segurá-lo cegaria a medição da rede.
pub(crate) fn is_image(bytes: &[u8]) -> bool {
    match bytes {
        // Os pacotes de controle usam os mesmos dois bits, e tipos de 192 a 223 (RFC 5761).
        [128..=191, kind, ..] => !(192..=223).contains(kind),
        _ => false,
    }
}

/// Segura a imagem quando ela passaria do teto. As outras vias passam sempre, e o que elas gastam sai
/// da parte da imagem.
pub(crate) struct Meter {
    /// Bits e pacotes por segundo.
    rate: [f64; 2],
    left: [f64; 2],
    at: Instant,
}

impl Meter {
    pub fn new(now: Instant, bits_per_second: u32, packets_per_second: u32) -> Self {
        let rate = [bits_per_second.into(), packets_per_second.into()];
        Self {
            rate,
            left: rate.map(|r| r * DEPTH),
            at: now,
        }
    }

    /// Se o pacote pode sair agora.
    pub fn admits(&mut self, now: Instant, bytes: &[u8]) -> bool {
        let time = now.saturating_duration_since(self.at).as_secs_f64();
        self.at = self.at.max(now);
        let cost = [bytes.len() as f64 * 8.0, 1.0];
        let mut fits = true;
        for ((left, rate), cost) in self.left.iter_mut().zip(self.rate).zip(cost) {
            *left = (*left + rate * time).min(rate * DEPTH);
            fits &= *left >= cost;
        }
        if !fits && is_image(bytes) {
            return false;
        }
        for ((left, rate), cost) in self.left.iter_mut().zip(self.rate).zip(cost) {
            *left = (*left - cost).max(-rate * DEPTH);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Um pacote de imagem, um de controle da imagem e um das outras vias.
    const IMAGE: [u8; 1200] = first(128, 100);
    const CONTROL: [u8; 100] = first(128, 205);
    const INPUT: [u8; 100] = first(23, 254);

    const fn first<const N: usize>(one: u8, two: u8) -> [u8; N] {
        let mut bytes = [0; N];
        bytes[0] = one;
        bytes[1] = two;
        bytes
    }

    /// Envia por dez segundos, `images` pacotes de imagem e `inputs` das outras vias por milissegundo.
    /// Devolve a vazão em bits e em pacotes por segundo, e quantos das outras vias passaram.
    fn run(meter: &mut Meter, start: Instant, images: u32, inputs: u32) -> (u64, u32, u32) {
        let (mut bits, mut packets, mut passed) = (0, 0, 0);
        for ms in 0..10_000 {
            let now = start + Duration::from_millis(ms);
            for _ in 0..inputs {
                if meter.admits(now, &INPUT) {
                    bits += INPUT.len() as u64 * 8;
                    packets += 1;
                    passed += 1;
                }
            }
            for _ in 0..images {
                if meter.admits(now, &IMAGE) {
                    bits += IMAGE.len() as u64 * 8;
                    packets += 1;
                }
            }
        }
        (bits / 10, packets / 10, passed)
    }

    #[test]
    fn a_imagem_nunca_passa_do_teto_e_as_outras_vias_nunca_param() {
        let start = Instant::now();
        // Quarenta e oito megabits por segundo de imagem, em um teto de vinte.
        let mut meter = Meter::new(start, 20_000_000, 100_000);
        let (bits, _, passed) = run(&mut meter, start, 5, 1);
        assert!((19_500_000..=20_300_000).contains(&bits), "{bits}");
        assert_eq!(passed, 10_000);

        // O teto de pacotes vale do mesmo jeito.
        let mut meter = Meter::new(start, u32::MAX, 4_000);
        let (_, packets, passed) = run(&mut meter, start, 5, 1);
        assert!((3_900..=4_060).contains(&packets), "{packets}");
        assert_eq!(passed, 10_000);

        // Mesmo gastando sozinhas mais do que o teto, elas passam. A imagem é que some.
        let mut meter = Meter::new(start, u32::MAX, 500);
        let (_, packets, passed) = run(&mut meter, start, 5, 1);
        assert!(packets <= 1_010, "{packets}");
        assert_eq!(passed, 10_000);
    }

    #[test]
    fn o_retorno_de_quem_assiste_nao_conta_como_imagem() {
        assert!(is_image(&IMAGE));
        for other in [&CONTROL[..], &INPUT, &[128], &[]] {
            assert!(!is_image(other));
        }
    }

    #[test]
    fn a_imagem_cabe_no_teto_com_folga() {
        // O teto que o sinalizador oferece.
        assert_eq!(image_limit(20_000_000, 4_000), 16_000_000);
        // Poucos pacotes por segundo limitam mais do que os bits.
        assert_eq!(image_limit(50_000_000, 2_500), 8_800_000);
        assert_eq!(image_limit(50_000_000, 1_000), 2_200_000);
        for (bits, packets) in [(0, 0), (u32::MAX, u32::MAX), (1, u32::MAX)] {
            let limit = image_limit(bits, packets);
            assert!(limit <= bits / 5 * 4, "{limit}");
        }
    }
}
