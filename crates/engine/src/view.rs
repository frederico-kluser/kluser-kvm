//! O que a interface mostra. Nada aqui é decidido pela interface.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use kkvm_ipc::{Capability, Ending, Rehearsal, Waiting};
use kkvm_lan_signaling::LanError;
use kkvm_media::{End, Screen};
use kkvm_net::Interface;
use kkvm_platform::{KeyUsage, Limitation, Monitor, SessionKind};
use kkvm_session::{Cause, Grants, PeerId, Role};
use kkvm_wire::{PointerMode, StopReason, VideoEnd};

use crate::Failure;

/// Retrato completo do aplicativo.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    /// Este computador.
    pub me: Me,
    /// Redes disponíveis.
    pub interfaces: Vec<Interface>,
    /// Rede escolhida, pelo nome no sistema.
    pub interface: Option<String>,
    /// Se a procura está ligada.
    pub searching: bool,
    /// Conexão com o sinalizador. Ausente ao iniciar.
    pub online: Option<crate::OnlineView>,
    /// A pessoa pausou o recebimento por código.
    pub code_paused: bool,
    /// A janela está recebendo pedidos pelo código local.
    pub code_listening: bool,
    /// Recepção aberta.
    pub receiving: Option<Receiving>,
    /// Preferência por ficar disponível aos pares, mesmo quando a recepção está suspensa.
    pub trusted_reception: bool,
    /// Autorizações desta instalação, sem expor identificadores de monitores.
    pub direct_access: Vec<(PeerId, Grants)>,
    /// Par para o qual o sistema está consultando a permissão de imagem.
    pub pending_display: Option<PeerId>,
    /// Se o sistema permite escolher um monitor para acesso direto.
    pub can_save_display: bool,
    /// Computadores conhecidos e vistos.
    pub computers: Vec<Computer>,
    /// Pareamento em andamento.
    pub pairing: Option<PairingView>,
    /// Sessão em andamento.
    pub session: Option<SessionView>,
    /// Como a última sessão terminou.
    pub outcome: Option<Outcome>,
    /// O que este computador consegue fazer.
    pub abilities: Option<Abilities>,
    /// Aviso para a pessoa.
    pub notice: Option<Notice>,
    /// Quem controla ou controlava este computador ainda pode estar por trás de um clique. Só encerrar e fechar
    /// avisos funciona.
    pub locked: bool,
    /// Se a consulta de formatos terminou, inclusive quando nenhum está disponível.
    pub video_checked: bool,
    /// Se este computador consegue mostrar a própria tela a quem o controla.
    pub can_show: bool,
    /// Se este computador consegue abrir a imagem da tela de outro.
    pub can_watch: bool,
}

/// Identidade desta instalação.
#[derive(Clone, PartialEq, Eq)]
pub struct Me {
    /// Só a chave pública, para cadastro manual a pedido da pessoa.
    pub public_key: PeerId,
    /// Nome mostrado aos outros.
    pub nickname: String,
    /// Forma curta da chave.
    pub short_id: String,
    /// A identidade se perde ao fechar o programa.
    pub ephemeral: bool,
    /// Tecla de saída e de parada.
    pub exit_key: KeyUsage,
}

impl std::fmt::Debug for Me {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Me")
            .field("ephemeral", &self.ephemeral)
            .finish_non_exhaustive()
    }
}

/// Recepção aberta na rede local.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receiving {
    /// Endereços em que este computador atende.
    pub addresses: Vec<SocketAddr>,
    /// Se aceita computadores novos.
    pub pairing: bool,
    /// Fim da janela temporária. Sem prazo, só os pares conhecidos são admitidos.
    pub until: Option<Instant>,
}

/// Situação de um computador na lista.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// Pareado, fora de vista.
    Known,
    /// Pareado, com a chave conferida agora, e recebendo.
    Available,
    /// Visto na rede e ainda não identificado.
    Checking,
    /// Visto na rede e não pareado. `true` se aceita parear.
    Stranger(bool),
    /// Usa uma versão incompatível.
    Incompatible,
    /// Anunciou e não respondeu.
    Silent(LanError),
}

/// Computador da lista.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Computer {
    /// Chave, só para os pareados.
    pub peer: Option<PeerId>,
    /// Nome para mostrar. Em um desconhecido, é só o que ele anuncia.
    pub nickname: String,
    /// Forma curta da chave, para distinguir nomes iguais.
    pub short_id: Option<String>,
    /// Onde foi visto, ou o último endereço conhecido.
    pub address: Option<SocketAddr>,
    /// Situação.
    pub standing: Standing,
}

/// Pareamento em andamento.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairingView {
    /// Nome que o outro computador diz ter.
    pub nickname: String,
    /// Número a comparar, em doze grupos. Vazio enquanto as fichas não foram trocadas.
    pub number: Vec<String>,
    /// Outro par já usa este nome.
    pub name_taken: bool,
    /// A pessoa daqui já confirmou.
    pub confirmed_here: bool,
    /// Quando vence.
    pub until: Instant,
}

/// Etapa de uma sessão, para mostrar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// O outro computador está decidindo.
    Asking,
    /// A pessoa daqui precisa decidir.
    Invited,
    /// Abrindo a conexão.
    Connecting,
    /// Conectado e sem controle. Falta ensaiar a tecla e começar, em quem controla.
    Ready,
    /// Falta o sistema, a pessoa soltar as teclas ou o outro lado confirmar.
    Arming,
    /// Controle em curso.
    Active,
    /// Encerrando.
    Leaving,
}

/// Sessão em andamento.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionView {
    /// Opção do convite assinado, ausente na rede local.
    pub reach: Option<kkvm_net::Reach>,
    /// Caminho em uso pela internet. Ausente na negociação e na rede local.
    pub route: Option<kkvm_net::RouteKind>,
    /// Papel deste computador.
    pub role: Role,
    /// Par.
    pub peer: PeerId,
    /// Nome do par, como foi guardado aqui.
    pub nickname: String,
    /// Etapa.
    pub stage: Stage,
    /// O que foi pedido, até a decisão; depois, o que foi permitido.
    pub grants: Grants,
    /// Se a tecla de saída já foi comprovada nesta sessão.
    pub proven: bool,
    /// Andamento do ensaio da tecla de saída.
    pub rehearsal: Option<Rehearsal>,
    /// O que falta para começar.
    pub waiting: Option<Waiting>,
    /// Modo do ponteiro. Antes de começar, o melhor que o momento permite.
    pub mode: PointerMode,
    /// Exceções a mostrar antes de começar.
    pub limitations: Vec<Limitation>,
    /// Monitores de quem recebe, com a geometria a que pertencem.
    pub monitors: (u16, Vec<Monitor>),
    /// Imagem da tela de quem recebe.
    pub image: ImageView,
    /// Ida e volta até o par.
    pub rtt: Option<Duration>,
    /// Quando a etapa vence.
    pub until: Option<Instant>,
    /// Quando o controle começou.
    pub since: Option<Instant>,
}

/// Etapa da imagem da tela.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageStage {
    /// Não há.
    #[default]
    Off,
    /// A pessoa em quem recebe escolhe o que mostrar.
    Choosing,
    /// Escolhida, e ainda não apareceu.
    Opening,
    /// Em dia. Em quem recebe, está sendo mostrada.
    Live,
    /// Parou de chegar. O que está na janela pode não ser mais o que acontece lá. Em quem recebe, parou de sair,
    /// porque a rede ou este computador não dá conta dela.
    Stalled,
}

/// Imagem da tela de quem recebe.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImageView {
    /// Etapa.
    pub stage: ImageStage,
    /// Onde a imagem mais nova aparece, em quem controla.
    pub screen: Option<Screen>,
    /// Número do monitor mostrado, se deu para reconhecer.
    pub monitor: Option<u8>,
    /// Clicar espera: a imagem parou, ou ainda não mostra os monitores como eles estão agora.
    pub held: bool,
    /// Por que a última acabou, ou não chegou a aparecer.
    pub ended: Option<ImageEnd>,
}

/// Por que a imagem acabou, ou não chegou a aparecer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageEnd {
    /// A pessoa daqui não quis mais.
    Here,
    /// O outro computador encerrou.
    There(VideoEnd),
    /// A captura deste computador acabou.
    Capture(End),
    /// Este computador não comprime nenhum formato que o outro abre.
    NoFormat,
    /// Este computador não conseguiu abrir a imagem.
    Decoder,
    /// Nada chegou a tempo.
    Late,
}

impl ImageEnd {
    /// Explicação para a pessoa daqui. `other` é o nome do outro computador.
    pub fn describe(self, role: Role, other: &str) -> String {
        match (self, role) {
            (Self::Here, Role::Controller) => "Você desligou a imagem.".into(),
            (Self::Here, Role::Receiver) => "Você deixou de mostrar a tela.".into(),
            (Self::There(VideoEnd::Stopped), Role::Controller) => {
                format!("A pessoa em {other} não escolheu o que mostrar.")
            }
            (Self::There(VideoEnd::Stopped | VideoEnd::Revoked), Role::Receiver) => {
                format!("{other} desligou a imagem.")
            }
            (Self::There(VideoEnd::Revoked), Role::Controller) => {
                format!("{other} deixou de mostrar a tela.")
            }
            (Self::There(VideoEnd::NoFormat), _) => {
                format!("{other} não envia a imagem em um formato que este computador abre.")
            }
            (Self::There(VideoEnd::Failed), Role::Controller) => {
                format!("A captura da tela de {other} falhou.")
            }
            (Self::There(VideoEnd::Failed), Role::Receiver) => {
                format!("{other} não conseguiu abrir a imagem.")
            }
            (Self::Capture(end), _) => end.describe().into(),
            (Self::NoFormat, _) => {
                format!("{other} não abre a imagem em um formato que este computador envia.")
            }
            (Self::Decoder, _) => "Este computador não conseguiu abrir a imagem.".into(),
            (Self::Late, _) => format!("A imagem de {other} não chegou."),
        }
    }

    /// Se pedir de novo pode dar em outra coisa.
    pub const fn can_retry(self) -> bool {
        !matches!(self, Self::NoFormat | Self::There(VideoEnd::NoFormat))
    }

    /// Se foi uma escolha, e não um problema.
    pub const fn is_choice(self) -> bool {
        match self {
            Self::Here | Self::There(VideoEnd::Stopped | VideoEnd::Revoked) => true,
            Self::Capture(end) => end.is_choice(),
            _ => false,
        }
    }
}

/// O que este computador consegue fazer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Abilities {
    /// Sessão gráfica.
    pub session: SessionKind,
    /// Situação de cada função.
    pub list: Vec<Capability>,
}

/// Aviso para a pessoa.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// Algo não deu certo.
    Problem(Failure),
    /// Pareamento concluído.
    Paired(String),
    /// A sessão terminou com teclas pressionadas aqui, e o sistema ainda não deixou soltá-las.
    StuckKeys,
}

/// Como uma sessão terminou.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// O convite foi pela internet. Uma repetição deve passar novamente pelo servidor.
    pub online: bool,
    /// Papel deste computador nela.
    pub role: Role,
    /// O par.
    pub peer: PeerId,
    /// Nome do par.
    pub nickname: String,
    /// Se o controle chegou a começar.
    pub started: bool,
    /// Causa registrada pela sessão.
    pub cause: Cause,
    /// O que impediu o começo, se foi o caso.
    pub failure: Option<Failure>,
    /// O que o processo de entrada informou ao terminar.
    pub ending: Option<Ending>,
    /// Como a imagem terminou, se houve uma e ela acabou antes.
    pub image: Option<ImageEnd>,
}

impl std::fmt::Display for Outcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(failure) = &self.failure {
            return failure.fmt(f);
        }
        if self.cause == Cause::LeaseExpired {
            return f.write_str("O servidor deixou de renovar a autorização. O controle terminou.");
        }
        let other = &self.nickname;
        let by_peer = self.ending.is_some_and(|e| e.by_peer) || self.cause == Cause::PeerStop;
        let mine = |mine: &str, theirs: &str| match by_peer {
            true => format!("{other} {theirs}"),
            false => mine.to_owned(),
        };
        let text = match self.ending.map(|e| (e.reason, e.device)) {
            Some((_, Some(error))) => format!("O controle terminou: {error}."),
            _ if !self.started && self.is_expected() && self.cause != Cause::Refused => {
                mine("Você cancelou a sessão.", "cancelou a sessão.")
            }
            Some((StopReason::ControllerExit | StopReason::ReceiverStop, _)) => {
                mine("Você encerrou o controle.", "encerrou o controle.")
            }
            Some((StopReason::Revoked, _)) => {
                mine("Você retirou a permissão.", "retirou a permissão.")
            }
            Some((StopReason::Timeout, _)) => {
                format!("A comunicação com {other} parou, e o controle foi encerrado nos dois lados.")
            }
            Some((StopReason::CaptureLost, _)) => mine(
                "O sistema devolveu o teclado e o mouse a este computador.",
                "deixou de capturar o teclado e o mouse.",
            ),
            Some((StopReason::InjectionLost, _)) => mine(
                "O sistema deixou de aceitar os comandos recebidos.",
                "deixou de aceitar os comandos.",
            ),
            Some((StopReason::Overload, _)) => {
                "A rede não acompanhou os comandos. Nada atrasado foi aplicado.".into()
            }
            Some((StopReason::SessionChanged, _)) => mine(
                "A tela foi bloqueada ou trocada de usuário.",
                "bloqueou a tela ou trocou de usuário.",
            ),
            Some((StopReason::LocalConflict, _)) => {
                "Uma tecla em uso foi pressionada no computador controlado. Ele voltou para quem está lá."
                    .into()
            }
            Some((StopReason::Incompatible, _)) => {
                format!("{other} não aceita este modo de ponteiro.")
            }
            Some((StopReason::Protocol, _)) => {
                format!("{other} enviou algo fora do combinado, e a sessão foi encerrada.")
            }
            Some((StopReason::ProcessLost, _)) => mine(
                "O programa parou de responder, e o controle foi encerrado.",
                "parou de responder.",
            ),
            Some((StopReason::ImageLost, _)) => match self.image {
                Some(end) => format!(
                    "{} O controle foi encerrado.",
                    end.describe(self.role, other)
                ),
                None => "A imagem da tela parou, e o controle foi encerrado.".into(),
            },
            None => match self.cause {
                Cause::Refused => format!("Você recusou o pedido de {other}."),
                Cause::Expired => "O prazo acabou sem o controle começar.".into(),
                Cause::LinkLost => format!("A conexão com {other} caiu."),
                Cause::ProcessLost => "O programa auxiliar parou, e o controle foi encerrado.".into(),
                _ => mine("A sessão terminou.", "encerrou a sessão."),
            },
        };
        f.write_str(&text)
    }
}

impl Outcome {
    /// Se quem controlava parou só porque a imagem caiu. Continuar sem ela é uma escolha dessa pessoa, em uma
    /// sessão nova.
    pub fn lost_sight(&self) -> bool {
        let reason = self.ending.map(|e| e.reason);
        self.role == Role::Controller && reason == Some(StopReason::ImageLost)
    }

    /// Se foi uma saída normal, pedida por alguém.
    pub fn is_expected(&self) -> bool {
        let reason = self.ending.map(|e| (e.reason, e.device));
        self.failure.is_none()
            && matches!(
                reason,
                None | Some((StopReason::ControllerExit | StopReason::ReceiverStop, None))
            )
            && matches!(
                self.cause,
                Cause::LocalStop | Cause::PeerStop | Cause::Cancelled | Cause::Refused
            )
    }
}
