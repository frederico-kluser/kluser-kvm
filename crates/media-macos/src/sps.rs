//! O que os parâmetros da sequência (SPS) de um vídeo H.264 dizem da imagem.
//!
//! Os campos e a ordem são os da recomendação H.264 do ITU-T, itens 7.3.2.1.1 e E.1. Eles chegam da rede:
//! nada aqui confia no que está escrito.

use kkvm_media::Matrix;

/// Perfis que dizem também o formato das cores.
const WITH_CHROMA: [u32; 13] = [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135];
/// Tamanho das barras dito por extenso.
const EXTENDED: u32 = 255;
/// Pixels do maior quadro que o nível 4.2 permite: 8704 blocos de 16 × 16.
const LARGEST: u32 = 8_704 * 256;

/// O que interessa de um SPS.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Sps {
    pub profile: u32,
    /// Nível vezes dez.
    pub level: u32,
    /// Tamanho em pixels, já sem as sobras.
    pub size: (u32, u32),
    /// Se o preto é 0 e o branco é 255.
    pub full: Option<bool>,
    /// Código da matriz de cores.
    pub matrix: Option<u32>,
    /// Quantos quadros o decodificador pode segurar para pôr em ordem.
    pub reorder: Option<u32>,
}

impl Sps {
    /// Lê uma unidade SPS, com o byte de tipo. `None` se ela está cortada, não faz sentido ou pede uma imagem
    /// maior que a combinada.
    pub(crate) fn read(unit: &[u8]) -> Option<Self> {
        let mut bits = Bits::new(unit.get(1..)?);
        let mut sps = Self {
            profile: bits.take(8)?,
            ..Self::default()
        };
        bits.take(8)?;
        sps.level = bits.take(8)?;
        bits.number()?;
        let mut chroma = 1;
        if WITH_CHROMA.contains(&sps.profile) {
            chroma = bits.number()?;
            // Três planos separados: cada um vale como preto e branco.
            if chroma == 3 && bits.flag()? {
                chroma = 0;
            }
            bits.number()?;
            bits.number()?;
            bits.flag()?;
            if bits.flag()? {
                for list in 0..if chroma == 3 { 12 } else { 8 } {
                    if bits.flag()? {
                        bits.skip_weights(if list < 6 { 16 } else { 64 })?;
                    }
                }
            }
        }
        bits.number()?;
        match bits.number()? {
            0 => {
                bits.number()?;
            }
            1 => {
                bits.flag()?;
                bits.number()?;
                bits.number()?;
                for _ in 0..bits.number()? {
                    bits.number()?;
                }
            }
            _ => {}
        }
        bits.number()?;
        bits.flag()?;
        let columns = bits.number()?.checked_add(1)?;
        let rows = bits.number()?.checked_add(1)?;
        // Em vídeo entrelaçado, cada linha de blocos vale por duas.
        let fields = if bits.flag()? { 1 } else { 2 };
        if fields == 2 {
            bits.flag()?;
        }
        bits.flag()?;
        let mut crop = [0; 4];
        if bits.flag()? {
            for side in &mut crop {
                *side = bits.number()?;
            }
        }
        let across = if matches!(chroma, 1 | 2) { 2 } else { 1 };
        let down = if chroma == 1 { 2 } else { 1 } * fields;
        let side = |blocks: u32, step: u32, before: u32, after: u32| {
            let cut = before.checked_add(after)?.checked_mul(step)?;
            blocks.checked_mul(16)?.checked_sub(cut).filter(|s| *s > 0)
        };
        let width = side(columns, across, crop[0], crop[1])?;
        let height = side(rows.checked_mul(fields)?, down, crop[2], crop[3])?;
        width.checked_mul(height).filter(|area| *area <= LARGEST)?;
        sps.size = (width, height);
        if bits.flag()? {
            // Se esta parte opcional está cortada, o resto continua valendo.
            let _ = sps.read_usability(&mut bits);
        }
        Some(sps)
    }

    /// Dados opcionais sobre como mostrar o vídeo (VUI).
    fn read_usability(&mut self, bits: &mut Bits<'_>) -> Option<()> {
        if bits.flag()? && bits.take(8)? == EXTENDED {
            bits.take(32)?;
        }
        if bits.flag()? {
            bits.flag()?;
        }
        if bits.flag()? {
            bits.take(3)?;
            self.full = Some(bits.flag()?);
            if bits.flag()? {
                bits.take(16)?;
                self.matrix = Some(bits.take(8)?);
            }
        }
        if bits.flag()? {
            bits.number()?;
            bits.number()?;
        }
        if bits.flag()? {
            bits.take(32)?;
            bits.take(32)?;
            bits.flag()?;
        }
        let limits = [bits.skip_limits()?, bits.skip_limits()?];
        if limits.contains(&true) {
            bits.flag()?;
        }
        bits.flag()?;
        if bits.flag()? {
            bits.flag()?;
            for _ in 0..4 {
                bits.number()?;
            }
            self.reorder = Some(bits.number()?);
        }
        Some(())
    }

    /// Como os valores viram RGB. Sem o código, vale o costume.
    pub(crate) fn weights(&self) -> Matrix {
        match self.matrix {
            Some(1) => Matrix::Bt709,
            Some(5 | 6) => Matrix::Bt601,
            _ if self.size.1 < 720 => Matrix::Bt601,
            _ => Matrix::Bt709,
        }
    }
}

/// Lê bit a bit, pulando os bytes que evitam um marcador no meio dos dados.
struct Bits<'a> {
    bytes: &'a [u8],
    /// Próximo bit do primeiro byte.
    bit: u32,
    /// Bytes zero seguidos já lidos.
    zeros: u32,
}

impl<'a> Bits<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        let (bit, zeros) = (0, 0);
        Self { bytes, bit, zeros }
    }

    fn flag(&mut self) -> Option<bool> {
        Some(self.take(1)? == 1)
    }

    fn take(&mut self, count: u32) -> Option<u32> {
        let mut value = 0;
        for _ in 0..count {
            if self.bit == 0 && self.zeros >= 2 && self.bytes.first() == Some(&3) {
                self.bytes = &self.bytes[1..];
                self.zeros = 0;
            }
            let (byte, rest) = self.bytes.split_first()?;
            value = value << 1 | u32::from(byte >> (7 - self.bit) & 1);
            self.bit += 1;
            if self.bit == 8 {
                self.zeros = if *byte == 0 { self.zeros + 1 } else { 0 };
                (self.bytes, self.bit) = (rest, 0);
            }
        }
        Some(value)
    }

    /// Número sem sinal, no código de Exp-Golomb.
    fn number(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while !self.flag()? {
            zeros += 1;
            if zeros == 32 {
                return None;
            }
        }
        Some((1 << zeros) - 1 + self.take(zeros)?)
    }

    /// Pula uma lista de pesos, em que cada um é dito pela diferença para o anterior.
    fn skip_weights(&mut self, count: u32) -> Option<()> {
        let (mut last, mut next) = (8, 8);
        for _ in 0..count {
            if next != 0 {
                let coded = i64::from(self.number()?);
                let step = (coded + 1) / 2;
                let step = if coded % 2 == 0 { -step } else { step };
                next = (last + step).rem_euclid(256);
            }
            if next != 0 {
                last = next;
            }
        }
        Some(())
    }

    /// Pula os limites de taxa, e diz se eles existem.
    fn skip_limits(&mut self) -> Option<bool> {
        if !self.flag()? {
            return Some(false);
        }
        let last = self.number()?;
        self.take(8)?;
        for _ in 0..=last {
            self.number()?;
            self.number()?;
            self.flag()?;
        }
        self.take(20)?;
        Some(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Os quatro primeiros saíram do VideoToolbox. O último é de outro codificador, com tempo, sem cores e com
    // bytes que evitam um marcador.
    const HD: &str = "2764002aac1314501e0089f966a0202020f0804258";
    const STANDING: &str = "2764002aac1314501100f1e5e6a0202020f0804258";
    const SMALL: &str = "2764001eac1314240a02ff966a0202020f08042260";
    const SMALL_FULL: &str = "2764001eac1314240a02ff966e0202020f08042260";
    const OTHER: &str = "6764001facd9405005bb0110000003001000000303c0f1831960";

    fn bytes(hex: &str) -> Vec<u8> {
        let digit = |at| u8::from_str_radix(&hex[at..at + 2], 16).expect("hexadecimal");
        (0..hex.len()).step_by(2).map(digit).collect()
    }

    fn read(hex: &str) -> Sps {
        Sps::read(&bytes(hex)).expect("SPS válido")
    }

    #[test]
    fn le_tamanho_nivel_cores_e_ordem() {
        let hd = Sps {
            profile: 100,
            level: 42,
            size: (1_920, 1_080),
            full: Some(false),
            matrix: Some(1),
            reorder: Some(0),
        };
        assert_eq!(read(HD), hd);
        let size = (1_080, 1_920);
        assert_eq!(read(STANDING), Sps { size, ..hd });
        let (level, size) = (30, (640, 360));
        let small = Sps { level, size, ..hd };
        assert_eq!(read(SMALL), small);
        let full = Some(true);
        assert_eq!(read(SMALL_FULL), Sps { full, ..small });
        let other = Sps {
            profile: 100,
            level: 31,
            size: (1_280, 720),
            full: None,
            matrix: None,
            reorder: Some(2),
        };
        assert_eq!(read(OTHER), other);
    }

    #[test]
    fn sem_dizer_a_matriz_vale_o_costume() {
        assert_eq!(read(SMALL).weights(), Matrix::Bt709);
        assert_eq!(read(OTHER).weights(), Matrix::Bt709);
        let untold = |matrix, height| Sps {
            matrix,
            size: (640, height),
            ..Sps::default()
        };
        assert_eq!(untold(None, 719).weights(), Matrix::Bt601);
        assert_eq!(untold(Some(2), 720).weights(), Matrix::Bt709);
        assert_eq!(untold(Some(6), 1_080).weights(), Matrix::Bt601);
    }

    #[test]
    fn cortado_ou_estragado_nunca_da_uma_imagem_fora_do_limite() {
        for hex in [HD, STANDING, SMALL, SMALL_FULL, OTHER] {
            let whole = bytes(hex);
            let size = read(hex).size;
            for length in 0..whole.len() {
                let cut = Sps::read(&whole[..length]);
                assert!(cut.is_none_or(|sps| sps.size == size), "{hex} até {length}");
            }
            for (at, bit) in (0..whole.len()).flat_map(|at| (0..8).map(move |bit| (at, bit))) {
                let mut wrong = whole.clone();
                wrong[at] ^= 1 << bit;
                if let Some(Sps { size: (w, h), .. }) = Sps::read(&wrong) {
                    assert!(
                        w > 0 && h > 0 && w * h <= LARGEST,
                        "{hex}, byte {at}, bit {bit}"
                    );
                }
            }
        }
        // Tudo zero, tudo um e números enormes.
        for byte in 0..=255 {
            let _ = Sps::read(&[byte; 64]);
        }
    }

    #[test]
    fn uma_imagem_grande_demais_e_recusada() {
        // Perfil simples, tudo zero até o tamanho, que é dito em blocos menos um.
        let sps = |columns: u32, rows: u32| {
            let number = |value: u32| {
                let bits = format!("{:b}", value + 1);
                "0".repeat(bits.len() - 1) + &bits
            };
            let head = [66, 0, 51].map(|byte| format!("{byte:08b}")).concat();
            let size = number(columns - 1) + &number(rows - 1);
            // Número, contador, ordem, referências, falha permitida, tamanho, progressivo e o resto desligado.
            let all =
                head + "1" + "1" + "1" + "1" + "1" + "0" + &size + "1" + "0" + "0" + "0" + "1";
            let padded = format!("{all:0<width$}", width = all.len().next_multiple_of(8));
            let byte = |at| u8::from_str_radix(&padded[at..at + 8], 2).expect("binário");
            let mut unit = vec![0x67];
            unit.extend((0..padded.len()).step_by(8).map(byte));
            unit
        };
        let read = |columns, rows| Sps::read(&sps(columns, rows)).map(|sps| sps.size);
        assert_eq!(read(120, 68), Some((1_920, 1_088)));
        assert_eq!(read(128, 68), Some((2_048, 1_088)));
        assert_eq!(read(129, 68), None);
        assert_eq!(read(4_096, 4_096), None);
        assert_eq!(read(u32::MAX - 1, 2), None);
    }
}
