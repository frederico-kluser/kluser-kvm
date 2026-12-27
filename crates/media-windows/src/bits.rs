//! Leitura e escrita bit a bit, como nos cabeçalhos do H.264.

/// Lê bits, do mais alto ao mais baixo de cada byte. Depois do fim devolve `None`.
pub struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    /// Bits já lidos.
    pub fn position(&self) -> usize {
        self.at
    }

    pub fn flag(&mut self) -> Option<bool> {
        let byte = self.bytes.get(self.at / 8)?;
        let bit = byte >> (7 - self.at % 8) & 1;
        self.at += 1;
        Some(bit == 1)
    }

    /// Um número de até 32 bits.
    pub fn bits(&mut self, count: u32) -> Option<u32> {
        (0..count).try_fold(0, |all, _| Some(all << 1 | u32::from(self.flag()?)))
    }

    /// Um número que ocupa menos bits quanto menor for (Exp-Golomb).
    pub fn number(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while !self.flag()? {
            zeros += 1;
            if zeros == 32 {
                return None;
            }
        }
        Some((1 << zeros) - 1 + self.bits(zeros)?)
    }

    /// O mesmo, com sinal.
    pub fn signed(&mut self) -> Option<i64> {
        let number = i64::from(self.number()?);
        let half = (number + 1) / 2;
        Some(if number % 2 == 1 { half } else { -half })
    }
}

/// Escreve o que [`Reader`] lê.
#[derive(Default)]
pub struct Writer {
    bytes: Vec<u8>,
    /// Bits escritos no último byte.
    used: u32,
}

impl Writer {
    pub fn flag(&mut self, bit: bool) {
        if self.used.is_multiple_of(8) {
            self.bytes.push(0);
            self.used = 0;
        }
        if let Some(last) = self.bytes.last_mut() {
            *last |= u8::from(bit) << (7 - self.used);
        }
        self.used += 1;
    }

    pub fn bits(&mut self, value: u32, count: u32) {
        for place in (0..count).rev() {
            self.flag(value >> place & 1 == 1);
        }
    }

    pub fn number(&mut self, value: u32) {
        let next = value + 1;
        let length = next.ilog2();
        self.bits(0, length);
        self.bits(next, length + 1);
    }

    /// Marca o fim e completa o último byte com zeros.
    pub fn finish(mut self) -> Vec<u8> {
        self.flag(true);
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn o_que_se_escreve_se_le() {
        let mut out = Writer::default();
        out.flag(true);
        out.bits(0b1011, 4);
        let numbers = [0, 1, 2, 3, 7, 8, 254, 255, 65_535, u32::MAX - 1];
        for number in numbers {
            out.number(number);
        }
        let bytes = out.finish();
        let mut read = Reader::new(&bytes);
        assert_eq!(read.flag(), Some(true));
        assert_eq!(read.bits(4), Some(0b1011));
        for number in numbers {
            assert_eq!(read.number(), Some(number));
        }
        assert_eq!(read.flag(), Some(true), "a marca do fim");
    }

    #[test]
    fn numeros_com_sinal_alternam() {
        let mut out = Writer::default();
        (0..5).for_each(|n| out.number(n));
        let bytes = out.finish();
        let mut read = Reader::new(&bytes);
        let all: Vec<_> = (0..5).map_while(|_| read.signed()).collect();
        assert_eq!(all, [0, 1, -1, 2, -2]);
    }

    #[test]
    fn depois_do_fim_nao_ha_nada() {
        let mut read = Reader::new(&[0xFF]);
        assert_eq!(read.bits(8), Some(255));
        assert_eq!(
            (read.flag(), read.bits(1), read.number()),
            (None, None, None)
        );
        // Zeros sem fim não prendem a leitura nem estouram a conta.
        assert_eq!(Reader::new(&[0; 64]).number(), None);
    }
}
