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
    ///
    /// `is_physical` só responde por quem não segurava o código. Um aparelho desligado solta tudo ao
    /// sair, e quando as solturas são lidas ele já pode não existir.
    pub fn up<E>(
        &mut self,
        device: u16,
        code: u32,
        is_physical: impl FnOnce() -> Result<bool, E>,
    ) -> Result<bool, E> {
        if let Some(index) = self.0.iter().position(|held| *held == (device, code)) {
            self.0.swap_remove(index);
        } else if !is_physical()? {
            return Ok(false);
        }
        Ok(!self.contains(code))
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

    /// Subida em um aparelho que o servidor ainda conhece.
    fn up(keys: &mut Pressed, device: u16, code: u32) -> bool {
        keys.up(device, code, || Ok::<_, ()>(true)).unwrap()
    }

    #[test]
    fn dois_teclados_formam_uma_unica_transicao() {
        let mut keys = Pressed::default();
        assert!(keys.down(10, 38));
        assert!(!keys.down(10, 38), "repetição do mesmo teclado");
        assert!(!keys.down(11, 38), "outro teclado com a mesma tecla");
        assert!(keys.down(11, 39));
        assert!(!up(&mut keys, 10, 38), "o segundo teclado ainda segura");
        assert!(up(&mut keys, 11, 38));
        assert!(!keys.is_empty());
        assert!(up(&mut keys, 11, 39));
        assert!(keys.is_empty());
        assert!(up(&mut keys, 11, 40), "subida de algo pressionado antes");
    }

    #[test]
    fn soltura_de_um_aparelho_que_ja_sumiu_ainda_vale() {
        let gone = || Ok::<_, ()>(false);
        let mut keys = Pressed::default();
        keys.down(10, 38);
        assert_eq!(keys.up(10, 38, gone), Ok(true));
        assert!(keys.is_empty());
        // De quem não segurava nada, a pergunta decide.
        keys.down(11, 38);
        assert_eq!(
            keys.up(10, 38, gone),
            Ok(false),
            "o outro teclado ainda segura"
        );
        assert_eq!(keys.up(10, 39, gone), Ok(false), "nunca foi físico");
        assert_eq!(keys.up(10, 39, || Err("sem resposta")), Err("sem resposta"));
        assert!(keys.contains(38));
    }
}
