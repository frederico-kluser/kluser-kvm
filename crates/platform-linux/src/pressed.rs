//! O que está pressionado, por dispositivo.

/// Teclas ou botões físicos pressionados. Dois teclados podem segurar a mesma tecla: ela só desce
/// uma vez e só sobe quando ninguém mais a segura.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pressed(Vec<(u16, u32)>);

impl Pressed {
    /// Registra uma descida. Verdadeiro quando ninguém segurava o código.
    pub fn down(&mut self, device: u16, code: u32) -> bool {
        let first = !self.contains(code);
        if !self.0.contains(&(device, code)) {
            self.0.push((device, code));
        }
        first
    }

    /// Registra uma subida. Verdadeiro quando ninguém mais segura o código, inclusive se a descida
    /// não foi vista.
    pub fn up(&mut self, device: u16, code: u32) -> bool {
        self.0.retain(|held| *held != (device, code));
        !self.contains(code)
    }

    /// Se algum dispositivo segura o código.
    pub fn contains(&self, code: u32) -> bool {
        self.0.iter().any(|(_, held)| *held == code)
    }

    /// Se nada está pressionado.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dois_teclados_formam_uma_unica_transicao() {
        let mut keys = Pressed::default();
        assert!(keys.down(10, 38));
        assert!(!keys.down(10, 38), "repetição do mesmo teclado");
        assert!(!keys.down(11, 38), "outro teclado com a mesma tecla");
        assert!(keys.down(11, 39));
        assert!(!keys.up(10, 38), "o segundo teclado ainda segura");
        assert!(keys.up(11, 38));
        assert!(!keys.is_empty());
        assert!(keys.up(11, 39));
        assert!(keys.is_empty());
        assert!(keys.up(11, 40), "subida de algo pressionado antes");
    }
}
