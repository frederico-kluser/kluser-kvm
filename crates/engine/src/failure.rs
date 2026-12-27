use kkvm_discovery::DiscoveryError;
use kkvm_lan_signaling::LanError;
use kkvm_net::WireError;
use kkvm_pairing::{PairingError, StoreError};
use kkvm_signaling_protocol::{NegotiationError, RefusalReason};

/// Por que algo não deu certo. O texto diz o que a pessoa pode fazer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// Acesso ao sinalizador.
    Online(kkvm_online::OnlineError),
    /// Caminho pela internet.
    Path(kkvm_net::Troubles),
    /// Contato na rede local.
    Lan(LanError),
    /// Conversa assinada.
    Negotiation(NegotiationError),
    /// Pareamento.
    Pairing(PairingError),
    /// A pessoa ou o computador do outro lado recusou.
    Refused(RefusalReason),
    /// O contato por TCP funcionou e a conexão por UDP não abriu.
    NoDirectPath,
    /// O processo que opera a entrada não iniciou.
    NoAgent,
    /// Nenhuma rede escolhida.
    NoNetwork,
    /// A rede escolhida saiu do ar ou mudou de endereço.
    NetworkGone,
    /// O computador escolhido não foi encontrado, e não há endereço guardado.
    NotFound,
    /// O sistema não deixa este programa operar o teclado e o mouse daqui.
    CannotReceive,
    /// Ninguém daqui respondeu a um pedido.
    Unanswered,
    /// A janela saiu da frente durante o controle.
    WindowLost,
    /// Este computador estava sendo controlado sem que o aviso aparecesse.
    WarningHidden,
    /// O endereço digitado é deste computador.
    OwnAddress,
    /// Outra falha, com o texto do sistema.
    Other(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Online(e) => return e.fmt(f),
            Self::Path(e) => return e.fmt(f),
            Self::Lan(e) => return e.fmt(f),
            Self::Negotiation(e) => return e.fmt(f),
            Self::Pairing(e) => return e.fmt(f),
            Self::Other(text) => text,
            Self::Refused(RefusalReason::Declined) => "O pedido foi recusado no outro computador.",
            Self::Refused(RefusalReason::Busy) => "O outro computador já está em uma sessão.",
            Self::Refused(RefusalReason::Unable) => {
                "O outro computador não consegue receber agora. Confira as permissões nele."
            }
            Self::Refused(RefusalReason::TimedOut) => {
                "Ninguém respondeu ao pedido no outro computador."
            }
            Self::NoDirectPath => {
                "Os dois computadores se falaram por TCP, mas o UDP não passou. Libere o UDP do Kluser KVM no \
                 firewall dos dois. O modo somente rede local não usa outro caminho."
            }
            Self::NoAgent => {
                "O programa auxiliar que opera o teclado e o mouse não iniciou. Reinstale o Kluser KVM."
            }
            Self::NoNetwork => "Escolha a rede que os dois computadores usam.",
            Self::NetworkGone => "A rede escolhida saiu do ar ou mudou de endereço.",
            Self::CannotReceive => {
                "Falta a permissão do sistema para receber teclado e mouse neste computador. Confira em Ajustes."
            }
            Self::Unanswered => "O pedido venceu sem resposta.",
            Self::WindowLost => {
                "A janela saiu da frente, e o teclado e o mouse voltaram para este computador."
            }
            Self::WarningHidden => {
                "A janela com o aviso de controle ficou escondida, e a sessão foi encerrada."
            }
            Self::OwnAddress => {
                "Esse endereço é deste computador. Digite o que aparece no outro, em Receber."
            }
            Self::NotFound => {
                "Este computador não foi visto na rede. Ative a recepção nele ou digite o endereço."
            }
        })
    }
}

impl std::error::Error for Failure {}

impl From<kkvm_online::OnlineError> for Failure {
    fn from(e: kkvm_online::OnlineError) -> Self {
        Self::Online(e)
    }
}

impl From<LanError> for Failure {
    fn from(e: LanError) -> Self {
        Self::Lan(e)
    }
}

impl From<NegotiationError> for Failure {
    fn from(e: NegotiationError) -> Self {
        Self::Negotiation(e)
    }
}

impl From<PairingError> for Failure {
    fn from(e: PairingError) -> Self {
        Self::Pairing(e)
    }
}

impl From<WireError> for Failure {
    fn from(e: WireError) -> Self {
        Self::Other(e.to_string())
    }
}

impl From<DiscoveryError> for Failure {
    fn from(e: DiscoveryError) -> Self {
        Self::Other(e.to_string())
    }
}

impl From<StoreError> for Failure {
    fn from(e: StoreError) -> Self {
        Self::Other(e.to_string())
    }
}
