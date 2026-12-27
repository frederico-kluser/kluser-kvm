use std::error::Error;
use std::fmt::{Display, Formatter, Result};
use std::time::Duration;

use kkvm_signal_api::{Problem, Refusal};

/// Por que não deu certo, com o que a pessoa pode fazer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnlineError {
    /// Ninguém respondeu.
    Unreachable,
    /// O endereço responde, mas o sinalizador atrás dele não.
    ServerDown,
    /// Pedidos demais. Diz quanto esperar.
    TooMany(Duration),
    /// A conexão segura não pôde ser conferida.
    Certificate,
    /// Não há nada publicado no endereço.
    NotPublished,
    /// O endereço desvia para outro.
    Elsewhere,
    /// A resposta não faz sentido para esta versão.
    Protocol,

    /// A borda pede um código.
    CodeNeeded,
    /// A borda pede um código, e o perfil não diz como enviá-lo.
    GateUnknown,
    /// O que foi digitado não é um código.
    CodeMalformed,
    /// A borda não aceitou o código. Vem com o erro do relógio daqui, se ele for grande.
    CodeRejected(Option<ClockSkew>),
    /// O código já foi usado, aqui ou em outro computador.
    CodeReused,
    /// Foram códigos errados demais, e a borda não aceita outro por enquanto.
    TooManyCodes,
    /// A borda recusa este computador sem pedir código.
    EdgeRefused,
    /// A entrada na borda venceu durante o uso. Volte ao modo local antes de pedir outro código.
    EdgeExpired,
    /// Ainda há uma instalação ativa neste servidor.
    StillOnline,

    /// A chave desta instalação não está registrada no servidor.
    NotRegistered,
    /// O servidor foi iniciado com outro endereço.
    WrongOrigin,
    /// O acesso acabou, com a presença e as sessões. É preciso autenticar outra vez.
    AccessEnded,
    /// O par ou a sessão não está lá. O servidor não diz qual dos dois, de propósito.
    NotAvailable,
}

impl OnlineError {
    /// Se repetir daqui a pouco pode bastar, sem que a pessoa faça nada.
    pub fn is_temporary(&self) -> bool {
        matches!(
            self,
            Self::Unreachable | Self::ServerDown | Self::TooMany(_)
        )
    }

    /// O mesmo erro, visto por quem já tinha passado pela borda.
    pub(crate) fn in_use(self) -> Self {
        match self {
            Self::CodeNeeded => Self::EdgeExpired,
            other => other,
        }
    }
}

impl From<Problem> for OnlineError {
    fn from(problem: Problem) -> Self {
        match problem.error {
            Refusal::Unauthenticated => Self::AccessEnded,
            Refusal::WrongOrigin => Self::WrongOrigin,
            Refusal::NotRegistered => Self::NotRegistered,
            Refusal::NotAvailable => Self::NotAvailable,
            Refusal::TooMany => {
                let wait = problem.retry_after_ms.unwrap_or(1000);
                Self::TooMany(Duration::from_millis(wait))
            }
            Refusal::ShuttingDown => Self::ServerDown,
            _ => Self::Protocol,
        }
    }
}

impl Display for OnlineError {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        f.write_str(match self {
            Self::Unreachable => {
                "Não foi possível falar com o servidor. Confira a internet e tente de novo."
            }
            Self::ServerDown => {
                "O endereço responde, mas o sinalizador não. Confira se ele está ligado no computador em que roda."
            }
            Self::TooMany(_) => {
                "O servidor recebeu pedidos demais deste computador. Espere um pouco e tente de novo."
            }
            Self::Certificate => {
                "Não foi possível conferir a conexão segura com o servidor. Confira o endereço e a data deste computador. Se a rede inspeciona conexões, use outra."
            }
            Self::NotPublished => {
                "Não há sinalizador nesse endereço. Confira o endereço e se o servidor já foi publicado."
            }
            Self::Elsewhere => {
                "O endereço desvia para outro lugar, e este programa não o segue. Confira o endereço do servidor."
            }
            Self::Protocol => {
                "O servidor respondeu algo inesperado. Confira o endereço e se as versões são as mesmas."
            }
            Self::CodeNeeded => {
                "O servidor pede um código. Digite o que o seu aplicativo autenticador mostra agora."
            }
            Self::GateUnknown => {
                "O servidor pede um código, e este perfil não diz como enviá-lo. Configure a porta de entrada dele."
            }
            Self::CodeMalformed => "O código tem de 6 a 8 números. Confira e digite de novo.",
            Self::CodeRejected(None) => {
                "O código não foi aceito. Espere aparecer o próximo e digite-o logo. Se repetir, acerte a hora do aparelho que gera os códigos."
            }
            Self::CodeRejected(Some(skew)) => {
                return write!(
                    f,
                    "O código não foi aceito. {skew} Se é ele que gera os códigos, acerte a hora e digite o próximo."
                );
            }
            Self::CodeReused => {
                "Esse código já foi usado, talvez em outro computador. Espere aparecer o próximo e digite-o."
            }
            Self::TooManyCodes => {
                "Foram muitos códigos errados seguidos. Espere alguns minutos e use um código novo."
            }
            Self::EdgeRefused => {
                "A entrada do servidor recusou este computador. Se houve muitos códigos errados, espere alguns minutos. Se não, fale com quem administra o servidor."
            }
            Self::EdgeExpired => {
                "A entrada no servidor venceu, e o modo online foi encerrado. Digite um código novo para voltar."
            }
            Self::StillOnline => {
                "Este computador ainda está no modo online. Encerre-o antes de entrar de novo."
            }
            Self::NotRegistered => {
                "Este computador não está registrado no servidor. Peça a quem o administra que registre a ficha dele."
            }
            Self::WrongOrigin => {
                "O servidor foi iniciado com outro endereço. Use aqui o mesmo endereço que está nele."
            }
            Self::AccessEnded => {
                "O servidor encerrou o acesso deste computador: ele reiniciou, ou outro programa entrou com a mesma identidade. Entre de novo."
            }
            Self::NotAvailable => {
                "O outro computador não está disponível ou encerrou a sessão. Confira se ele está recebendo e faça outro pedido."
            }
        })
    }
}

impl Error for OnlineError {}

/// Quanto o relógio deste computador difere do relógio do servidor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockSkew {
    /// Segundos adiantado. Negativo, se estiver atrasado.
    pub ahead: i64,
}

impl ClockSkew {
    /// Diferença que já atrapalha um código, e metade da que atrapalha um convite.
    const NOTICEABLE: u64 = 60;

    /// Só existe se a diferença for grande o bastante para importar.
    pub(crate) fn noticeable(here: u64, there: u64) -> Option<Self> {
        let ahead = here as i64 - there as i64;
        (ahead.unsigned_abs() >= Self::NOTICEABLE).then_some(Self { ahead })
    }
}

impl Display for ClockSkew {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        let (amount, unit) = match self.ahead.unsigned_abs() {
            seconds @ 0..120 => (seconds, "s"),
            seconds @ 120..7200 => (seconds / 60, "min"),
            seconds => (seconds / 3600, "h"),
        };
        let side = if self.ahead > 0 {
            "adiantado"
        } else {
            "atrasado"
        };
        write!(f, "O relógio deste computador está {amount} {unit} {side}.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use OnlineError::*;

    #[test]
    fn cada_erro_tem_uma_frase_propria() {
        let skew = ClockSkew { ahead: 200 };
        let all = [
            Unreachable,
            ServerDown,
            TooMany(Duration::ZERO),
            Certificate,
            NotPublished,
            Elsewhere,
            Protocol,
            CodeNeeded,
            GateUnknown,
            CodeMalformed,
            CodeRejected(None),
            CodeRejected(Some(skew)),
            CodeReused,
            TooManyCodes,
            EdgeRefused,
            EdgeExpired,
            StillOnline,
            NotRegistered,
            WrongOrigin,
            AccessEnded,
            NotAvailable,
        ];
        let texts = all.map(|error| error.to_string());
        for (i, text) in texts.iter().enumerate() {
            // Uma frase diz o que houve, e outra diz o que fazer.
            assert!(
                text.ends_with('.') && text.matches(". ").count() >= 1,
                "{text}"
            );
            assert!(!texts[..i].contains(text), "{text}");
        }
    }

    #[test]
    fn so_a_rede_e_o_servidor_melhoram_sozinhos() {
        for error in [Unreachable, ServerDown, TooMany(Duration::ZERO)] {
            assert!(error.is_temporary());
        }
        for error in [
            CodeNeeded,
            EdgeRefused,
            EdgeExpired,
            AccessEnded,
            NotAvailable,
            Certificate,
        ] {
            assert!(!error.is_temporary());
        }
    }

    #[test]
    fn relogio_so_e_citado_quando_a_diferenca_importa() {
        assert_eq!(ClockSkew::noticeable(1059, 1000), None);
        assert_eq!(ClockSkew::noticeable(1000, 1059), None);
        let texts = [(1060, 1000), (1000, 1600), (99_999, 0)]
            .map(|(here, there)| ClockSkew::noticeable(here, there).unwrap().to_string());
        assert_eq!(
            texts,
            [
                "O relógio deste computador está 60 s adiantado.",
                "O relógio deste computador está 10 min atrasado.",
                "O relógio deste computador está 27 h adiantado.",
            ]
        );
    }
}
