use kkvm_platform::Held;

/// Resultado da limpeza.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Released {
    /// Solturas aceitas pelo sistema.
    pub released: u32,
    /// Teclas mantidas porque a pessoa daqui as está segurando.
    pub kept: u32,
    /// Teclas e botões que o sistema se recusou a soltar e que continuam registrados. A interface
    /// avisa quando não é zero.
    pub failed: u32,
}

/// Mais que o suficiente para duas mãos e um mouse, e pequeno o bastante para ser verificado
/// inteiro a cada evento.
const CAPACITY: usize = 64;

/// Conjunto em ordem de pressão, sem alocação.
#[derive(Clone)]
pub(crate) struct HeldSet {
    items: [Option<Held>; CAPACITY],
    len: usize,
}

impl Default for HeldSet {
    fn default() -> Self {
        Self {
            items: [None; CAPACITY],
            len: 0,
        }
    }
}

impl std::fmt::Debug for HeldSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "HeldSet({} itens)", self.len)
    }
}

impl HeldSet {
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    fn position(&self, held: Held) -> Option<usize> {
        self.items[..self.len].iter().position(|i| *i == Some(held))
    }

    pub(crate) fn contains(&self, held: Held) -> bool {
        self.position(held).is_some()
    }

    /// Devolve falso quando não há espaço.
    pub(crate) fn insert(&mut self, held: Held) -> bool {
        if self.contains(held) {
            return true;
        }
        let Some(slot) = self.items.get_mut(self.len) else {
            return false;
        };
        *slot = Some(held);
        self.len += 1;
        true
    }

    pub(crate) fn remove(&mut self, held: Held) -> bool {
        let Some(at) = self.position(held) else {
            return false;
        };
        self.items.copy_within(at + 1..self.len, at);
        self.len -= 1;
        self.items[self.len] = None;
        true
    }

    /// Do último pressionado ao primeiro.
    pub(crate) fn newest_first(&self) -> impl Iterator<Item = Held> {
        self.items[..self.len].iter().rev().flatten().copied()
    }
}
