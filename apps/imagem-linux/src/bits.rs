//! Os campos de um cabeçalho do H.264, que não respeitam a divisão em bytes.

/// Lê bits, do mais alto ao mais baixo de cada byte.
pub struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    fn bit(&mut self) -> Option<u32> {
        let byte = *self.bytes.get(self.at / 8)?;
        let bit = byte >> (7 - self.at % 8) & 1;
        self.at += 1;
        Some(bit.into())
    }

    /// Um campo de tamanho fixo, de até 32 bits.
    pub fn fixed(&mut self, bits: u32) -> Option<u32> {
        (0..bits).try_fold(0, |value, _| Some(value << 1 | self.bit()?))
    }

    /// Um campo de tamanho variável: tantos zeros quantos forem os bits depois do primeiro um.
    pub fn variable(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
        }
        // Mais do que isto não existe em um cabeçalho válido.
        let rest = self.fixed(Some(zeros).filter(|zeros| *zeros < 32)?)?;
        Some((1 << zeros) - 1 + rest)
    }
}

/// Escreve bits na mesma ordem.
#[derive(Default)]
pub struct Writer {
    bytes: Vec<u8>,
    /// Bits usados no último byte.
    used: u32,
}

impl Writer {
    pub fn fixed(&mut self, value: u32, bits: u32) {
        for shift in (0..bits).rev() {
            if self.used == 0 {
                self.bytes.push(0);
            }
            if let Some(last) = self.bytes.last_mut() {
                *last |= ((value >> shift & 1) as u8) << (7 - self.used);
            }
            self.used = (self.used + 1) % 8;
        }
    }

    pub fn variable(&mut self, value: u32) {
        let code = u64::from(value) + 1;
        let bits = 64 - code.leading_zeros();
        self.fixed(0, bits - 1);
        // O primeiro bit do código é sempre um.
        self.fixed(1, 1);
        self.fixed((code & ((1 << (bits - 1)) - 1)) as u32, bits - 1);
    }

    /// Fecha com o um e os zeros que completam o último byte.
    pub fn finish(mut self) -> Vec<u8> {
        self.fixed(1, 1);
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn o_que_se_escreve_se_le() {
        let values = [0, 1, 2, 3, 7, 8, 254, 255, 1 << 20, u32::MAX - 1];
        let mut writer = Writer::default();
        for value in values {
            writer.variable(value);
            writer.fixed(value & 0x1F, 5);
        }
        writer.fixed(u32::MAX, 32);
        let bytes = writer.finish();
        let mut reader = Reader::new(&bytes);
        for value in values {
            assert_eq!(reader.variable(), Some(value));
            assert_eq!(reader.fixed(5), Some(value & 0x1F));
        }
        assert_eq!(reader.fixed(32), Some(u32::MAX));
        assert_eq!(reader.fixed(1), Some(1));
    }

    #[test]
    fn codigos_conhecidos() {
        // 1, 010, 011, 00100: zero, um, dois e três.
        let mut reader = Reader::new(&[0b1010_0110, 0b0100_0000]);
        for value in 0..4 {
            assert_eq!(reader.variable(), Some(value));
        }
    }

    #[test]
    fn o_fim_dos_bytes_nao_vira_zero() {
        assert_eq!(Reader::new(&[0xFF]).fixed(9), None);
        assert_eq!(Reader::new(&[0; 3]).variable(), None);
        assert_eq!(Reader::new(&[0; 40]).variable(), None);
    }
}
