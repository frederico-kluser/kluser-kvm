//! Leitura e escrita little-endian sobre buffers limitados.

use crate::{MAX_PACKET, WireError};

/// Cursor de escrita em um buffer de pilha. Todo corpo do protocolo cabe com folga em
/// [`MAX_PACKET`], o que os testes verificam para cada tipo.
pub(crate) struct Writer {
    bytes: [u8; MAX_PACKET],
    len: usize,
}

macro_rules! put {
    ($($name:ident: $ty:ty),* $(,)?) => {$(
        pub(crate) fn $name(&mut self, value: $ty) {
            self.put(&value.to_le_bytes());
        }
    )*};
}

impl Writer {
    pub(crate) fn new() -> Self {
        Self {
            bytes: [0; MAX_PACKET],
            len: 0,
        }
    }

    fn put(&mut self, src: &[u8]) {
        let end = self.len + src.len();
        self.bytes[self.len..end].copy_from_slice(src);
        self.len = end;
    }

    put!(u8: u8, u16: u16, u32: u32, u64: u64, i32: i32, i64: i64);

    pub(crate) fn finish(self) -> ([u8; MAX_PACKET], usize) {
        (self.bytes, self.len)
    }
}

/// Cursor de leitura que nunca passa do fim.
pub(crate) struct Reader<'a> {
    bytes: &'a [u8],
}

macro_rules! take {
    ($($name:ident: $ty:ty),* $(,)?) => {$(
        pub(crate) fn $name(&mut self) -> Result<$ty, WireError> {
            Ok(<$ty>::from_le_bytes(self.take()?))
        }
    )*};
}

impl<'a> Reader<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self { bytes }
    }

    pub(crate) fn remaining(&self) -> usize {
        self.bytes.len()
    }

    fn take<const N: usize>(&mut self) -> Result<[u8; N], WireError> {
        let (head, tail) = self
            .bytes
            .split_first_chunk::<N>()
            .ok_or(WireError::Truncated)?;
        self.bytes = tail;
        Ok(*head)
    }

    take!(u8: u8, u16: u16, u32: u32, u64: u64, i32: i32, i64: i64);
}
