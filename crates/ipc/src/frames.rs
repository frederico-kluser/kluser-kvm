use crate::Message;

/// Maior mensagem aceita.
pub const MAX_FRAME: usize = 8 * 1024;

/// O outro lado do pipe não fala esta língua. Encerre o processo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Malformed;

impl std::fmt::Display for Malformed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("mensagem interna inválida")
    }
}

impl std::error::Error for Malformed {}

/// Mensagem pronta para o pipe, com o tamanho na frente.
pub fn frame<M: Message>(message: &M) -> Vec<u8> {
    let mut bytes = vec![0, 0];
    message.put(&mut bytes);
    let len = bytes.len() - 2;
    debug_assert!(len <= MAX_FRAME, "mensagem de {len} bytes");
    bytes[..2].copy_from_slice(&(len as u16).to_le_bytes());
    bytes
}

/// Junta os pedaços que chegam e separa as mensagens.
#[derive(Default)]
pub struct Frames {
    bytes: Vec<u8>,
    read: usize,
}

impl Frames {
    /// Acrescenta o que chegou.
    pub fn push(&mut self, chunk: &[u8]) {
        // O que já foi lido sai de uma vez, em vez de mover a sobra a cada mensagem.
        self.bytes.drain(..self.read);
        self.read = 0;
        self.bytes.extend_from_slice(chunk);
    }

    /// Próxima mensagem completa, se houver.
    pub fn next<M: Message>(&mut self) -> Result<Option<M>, Malformed> {
        let pending = &self.bytes[self.read..];
        let Some((len, rest)) = pending.split_first_chunk() else {
            return Ok(None);
        };
        let len = usize::from(u16::from_le_bytes(*len));
        if len > MAX_FRAME {
            return Err(Malformed);
        }
        let Some(mut body) = rest.get(..len) else {
            return Ok(None);
        };
        let message = M::take(&mut body).ok_or(Malformed)?;
        if !body.is_empty() {
            return Err(Malformed);
        }
        self.read += 2 + len;
        Ok(Some(message))
    }
}
