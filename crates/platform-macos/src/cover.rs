//! Se um tap continua íntegro. Perdeu, encerra: nada é reativado sozinho.

use kkvm_platform::DeviceError;

/// O que o vigia lê a cada passada.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Facts {
    /// Sessão gráfica na frente, com login feito e tela desbloqueada.
    pub(crate) session: bool,
    /// Houve aviso de suspensão, troca de usuário ou desligamento desde o início.
    pub(crate) interrupted: bool,
    /// O processo ainda tem Acessibilidade.
    pub(crate) trusted: bool,
    /// Algum programa ligou a entrada segura, como em um campo de senha.
    pub(crate) secure_input: bool,
    /// O sistema mantém o tap ligado e ele está respondendo.
    pub(crate) enabled: bool,
    /// Há tecla comum pressionada no teclado físico agora.
    pub(crate) typing: bool,
    /// Quantas teclas comuns já passaram pelo tap.
    pub(crate) seen: u32,
}

impl Facts {
    /// Para quem só observa. Um campo de senha em foco esconde o teclado, mas digitar senhas faz
    /// parte do uso: não é perda, e até ele fechar não dá para dizer que o tap está cego.
    pub(crate) fn tolerating_secure_input(self) -> Self {
        Self {
            secure_input: false,
            typing: self.typing && !self.secure_input,
            ..self
        }
    }
}

/// Regras de cobertura de um tap.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Cover {
    /// Já houve um instante sem teclas. O que estava pressionado antes de o tap existir não conta.
    neutral: bool,
    blind: u32,
}

impl Cover {
    /// Passadas com tecla pressionada, sem que o tap tenha visto nenhuma, até concluir que ele está
    /// cego. A folga cobre o caminho entre o teclado e o tap.
    const BLIND: u32 = 3;

    /// Por que o tap deixou de valer, se deixou. A causa mais geral vence.
    pub(crate) fn check(&mut self, facts: Facts) -> Option<DeviceError> {
        if !facts.session || facts.interrupted {
            return Some(DeviceError::SessionChanged);
        }
        if !facts.trusted {
            return Some(DeviceError::Permission);
        }
        if facts.secure_input {
            return Some(DeviceError::Busy);
        }
        if !facts.enabled {
            return Some(DeviceError::Lost);
        }
        self.is_blind(facts).then_some(DeviceError::Partial)
    }

    /// O sistema pode aceitar o tap e não entregar nada: permissão parcial, que ele não informa.
    fn is_blind(&mut self, facts: Facts) -> bool {
        self.neutral |= !facts.typing;
        if facts.seen == 0 && facts.typing && self.neutral {
            self.blind += 1;
        }
        facts.seen == 0 && self.blind >= Self::BLIND
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: Facts = Facts {
        session: true,
        interrupted: false,
        trusted: true,
        secure_input: false,
        enabled: true,
        typing: false,
        seen: 0,
    };

    const TYPING: Facts = Facts {
        typing: true,
        ..GOOD
    };

    #[test]
    fn cada_perda_tem_seu_motivo_e_a_mais_geral_vence() {
        let check = |facts| Cover::default().check(facts);
        assert_eq!(check(GOOD), None);
        let mut facts = Facts {
            enabled: false,
            ..GOOD
        };
        assert_eq!(check(facts), Some(DeviceError::Lost));
        facts.secure_input = true;
        assert_eq!(check(facts), Some(DeviceError::Busy));
        facts.trusted = false;
        assert_eq!(check(facts), Some(DeviceError::Permission));
        facts.interrupted = true;
        assert_eq!(check(facts), Some(DeviceError::SessionChanged));
        assert_eq!(
            check(Facts {
                session: false,
                ..GOOD
            }),
            Some(DeviceError::SessionChanged)
        );
    }

    #[test]
    fn tap_que_nunca_ve_tecla_e_descoberto_mesmo_com_toques_curtos() {
        let mut cover = Cover::default();
        let polls = [GOOD, TYPING, GOOD, TYPING, GOOD, TYPING].map(|facts| cover.check(facts));
        assert_eq!(
            polls,
            [None, None, None, None, None, Some(DeviceError::Partial)]
        );
    }

    #[test]
    fn quem_so_observa_sobrevive_a_um_campo_de_senha() {
        let mut cover = Cover::default();
        let password = Facts {
            secure_input: true,
            ..TYPING
        };
        for facts in [GOOD, password, password, password, password] {
            assert_eq!(cover.check(facts.tolerating_secure_input()), None);
        }
        assert_eq!(cover.check(password), Some(DeviceError::Busy));
        let blind = [TYPING, TYPING, TYPING].map(|f| cover.check(f.tolerating_secure_input()));
        assert_eq!(blind, [None, None, Some(DeviceError::Partial)]);
    }

    #[test]
    fn um_tap_que_ja_viu_teclas_nao_e_cego() {
        let mut cover = Cover::default();
        // A tecla já estava pressionada quando a captura começou.
        for _ in 0..50 {
            assert_eq!(cover.check(TYPING), None);
        }
        // O tap viu a primeira tecla com atraso.
        for facts in [GOOD, TYPING, TYPING, Facts { seen: 1, ..TYPING }] {
            assert_eq!(cover.check(facts), None);
        }
        // Daí em diante, teclas que outro programa consome antes não significam tap cego.
        for _ in 0..50 {
            assert_eq!(cover.check(Facts { seen: 1, ..TYPING }), None);
        }
    }
}
