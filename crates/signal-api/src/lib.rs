//! Contrato HTTP entre o sinalizador e quem o usa.
//!
//! Os dois lados compilam contra estes tipos, então rota, limite e formato existem em um lugar só. O
//! texto para quem quer entender ou reimplementar está em `docs/api-signal.md`.
//!
//! O sinalizador fica atrás de uma borda que ele não controla: um túnel, com ou sem página de
//! entrada. Toda resposta dele, inclusive erro, traz [`MEDIA_TYPE`]. Uma resposta sem esse tipo veio
//! da borda, e nunca pode ser lida como parte de uma negociação.

#![forbid(unsafe_code)]

mod text;

pub use text::Blob;

use std::time::Duration;

use kkvm_identity::PeerId;
use kkvm_identity::envelope::Signed;
use minicbor::{Decode, Encode};
use serde::{Deserialize, Serialize};
use url::Url;

pub use kkvm_identity::envelope::MAX_ENVELOPE;

/// Tipo de mídia de toda resposta do sinalizador e de todo corpo enviado a ele.
pub const MEDIA_TYPE: &str = "application/vnd.kluser-kvm.signal.v1+json";

/// Versão do contrato, assinada na entrada.
pub const VERSION: u8 = 1;

/// Rotas. Nenhuma leva identificador: caminhos de URL costumam ficar no registro da borda.
pub mod route {
    /// `POST`: pede um desafio.
    pub const CHALLENGE: &str = "/v1/challenge";
    /// `POST`: entra, com o desafio assinado.
    pub const LOGIN: &str = "/v1/login";
    /// `PUT`: diz quem se aceita e abre ou fecha a visibilidade.
    pub const PRESENCE: &str = "/v1/presence";
    /// `GET`: pares visíveis agora.
    pub const PEERS: &str = "/v1/peers";
    /// `POST` envia um envelope; `GET` espera os que chegarem.
    pub const MESSAGES: &str = "/v1/messages";
    /// `POST`: renova a validade da sessão.
    pub const LEASE: &str = "/v1/lease";
    /// `POST`: pede os servidores de conexão.
    pub const RELAY: &str = "/v1/relay";
    /// `POST`: encerra a sessão.
    pub const END: &str = "/v1/end";
}

/// Tempo para assinar um desafio.
pub const CHALLENGE_LIFETIME: Duration = Duration::from_secs(30);
/// Validade do acesso obtido na entrada.
pub const ACCESS_LIFETIME: Duration = Duration::from_secs(15 * 60);
/// Quanto dura cada abertura de visibilidade.
pub const VISIBILITY: Duration = Duration::from_secs(120);
/// Quanto um envelope espera por quem o busque.
pub const MESSAGE_LIFETIME: Duration = Duration::from_secs(120);
/// Tempo para quem foi convidado responder.
pub const ANSWER_LIFETIME: Duration = Duration::from_secs(120);
/// Tempo entre a primeira resposta e a primeira renovação.
pub const START_LIFETIME: Duration = Duration::from_secs(60);
/// Maior espera de uma busca de mensagens. A borda corta respostas mais demoradas.
pub const MAX_WAIT: Duration = Duration::from_secs(15);
/// Validade concedida a cada renovação.
pub const LEASE: Duration = Duration::from_secs(45);
/// Intervalo entre renovações.
pub const RENEW_EVERY: Duration = Duration::from_secs(15);
/// Duração máxima de uma sessão. Nenhuma renovação passa daqui.
pub const SESSION_LIMIT: Duration = Duration::from_secs(60 * 60);
/// Validade de uma credencial de relay. Maior que a sessão, e não a prolonga.
pub const RELAY_LIFETIME: Duration = Duration::from_secs(75 * 60);

/// Maior corpo de um pedido que leva um envelope.
pub const MAX_BODY: usize = 24 * 1024;
/// Mais pares do que isto na lista de aceitos é recusado.
pub const MAX_ACCEPTS: usize = 256;
/// Mensagens de cada lado em uma sessão. A negociação usa duas, mais uma desistência.
pub const MAX_SEQUENCE: u32 = 8;
/// Envelopes devolvidos de uma vez.
pub const MAX_BATCH: usize = 4;

/// Teto de vazão por relay, abaixo do que os provedores toleram por conexão.
pub const RELAY_MAX_BITS_PER_SECOND: u32 = 20_000_000;
/// Teto de pacotes por relay, abaixo do que os provedores toleram por conexão.
pub const RELAY_MAX_PACKETS_PER_SECOND: u32 = 4_000;

/// Prova de posse da chave, assinada por quem entra.
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
#[cbor(map)]
pub struct Login {
    /// [`VERSION`].
    #[n(1)]
    pub version: u8,
    /// Origem que a pessoa configurou, como `https://kvm.example.com`. Impede que um servidor
    /// repasse a outro a entrada de alguém.
    #[n(2)]
    pub origin: String,
    /// O desafio recebido.
    #[cbor(n(3), with = "minicbor::bytes")]
    pub challenge: Vec<u8>,
}

impl Signed for Login {
    const DOMAIN: &'static str = "kluser-kvm/entrada-no-sinalizador/v1";
}

/// Resposta a [`route::CHALLENGE`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Challenge {
    /// Bytes a assinar. Valem uma vez, por [`CHALLENGE_LIFETIME`].
    pub challenge: Blob,
}

/// Pedido a [`route::LOGIN`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginRequest {
    /// Um [`Login`] assinado.
    pub envelope: Blob,
}

/// Resposta a [`route::LOGIN`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Access {
    /// Acesso, enviado em `Authorization: Bearer`. Um novo substitui o anterior.
    pub token: String,
    /// Quanto ainda vale.
    pub valid_for_ms: u64,
    /// Marca deste funcionamento do servidor. Muda quando ele reinicia e esquece as sessões.
    #[serde(with = "text::hex")]
    pub instance: [u8; 16],
}

impl std::fmt::Debug for Access {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Access")
            .field("valid_for_ms", &self.valid_for_ms)
            .finish_non_exhaustive()
    }
}

/// Pedido a [`route::PRESENCE`]. Substitui o anterior por inteiro.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Presence {
    /// Pares que esta instalação aceita. Tirar alguém daqui encerra a sessão com ele.
    #[serde(with = "text::hex_list")]
    pub accepts: Vec<PeerId>,
    /// Abre a visibilidade por [`VISIBILITY`], ou a fecha agora.
    pub visible: bool,
}

/// Resposta a [`route::PRESENCE`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Visibility {
    /// Quanto falta para a visibilidade fechar sozinha.
    pub visible_for_ms: u64,
}

/// Resposta a [`route::PEERS`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peers {
    /// Pares visíveis agora, em ordem de chave.
    #[serde(with = "text::hex_list")]
    pub peers: Vec<PeerId>,
}

/// Envelope a entregar, em `POST` [`route::MESSAGES`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Outgoing {
    /// Sessão em negociação, escolhida por quem convida.
    #[serde(with = "text::hex")]
    pub session: [u8; 16],
    /// Destino.
    #[serde(with = "text::hex")]
    pub to: PeerId,
    /// Ordem desta mensagem entre as que este lado enviou na sessão, a partir de 1. Repetir a mesma
    /// mensagem com o mesmo número não a entrega duas vezes.
    pub sequence: u32,
    /// Envelope assinado de ponta a ponta. O servidor não o interpreta.
    pub envelope: Blob,
}

/// Envelope recebido.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Incoming {
    /// Posição na caixa. Cresce sempre, nem sempre de um em um.
    pub cursor: u64,
    /// Sessão a que pertence.
    #[serde(with = "text::hex")]
    pub session: [u8; 16],
    /// Quem enviou, segundo o servidor. A prova é a assinatura do envelope.
    #[serde(with = "text::hex")]
    pub from: PeerId,
    /// Envelope assinado de ponta a ponta.
    pub envelope: Blob,
}

/// Resposta a `GET` [`route::MESSAGES`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inbox {
    /// O que há depois do cursor informado, em ordem. Vazio se a espera acabou.
    pub messages: Vec<Incoming>,
}

/// Pedido que só precisa dizer a sessão.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InSession {
    /// Sessão.
    #[serde(with = "text::hex")]
    pub session: [u8; 16],
}

/// Resposta a [`route::LEASE`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lease {
    /// Validade concedida agora, no máximo [`LEASE`].
    pub valid_for_ms: u64,
    /// Quanto falta para o limite da sessão.
    pub session_ends_in_ms: u64,
}

/// Resposta a [`route::RELAY`]. Sem relay, a rota direta continua possível.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Servers {
    /// Servidores STUN, como `stun:host:porta`.
    pub stun: Vec<String>,
    /// Credencial deste participante, se houver.
    pub relay: Option<Relay>,
    /// Por que há ou não há relay.
    pub relay_status: RelayStatus,
}

/// Situação do relay.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RelayStatus {
    /// Credencial emitida.
    Ready,
    /// Este servidor não tem relay.
    NotConfigured,
    /// Quem administra desligou novas emissões.
    Disabled,
    /// A cota acabou.
    OverQuota,
    /// O provedor não respondeu, ou recusou. Pode ser tentado de novo.
    #[serde(other)]
    Unavailable,
}

impl std::fmt::Display for RelayStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Ready => "Relay pronto.",
            Self::NotConfigured => "O servidor não tem relay. Só a conexão direta é possível.",
            Self::Disabled => "O relay do servidor está desligado. Só a conexão direta é possível.",
            Self::OverQuota => {
                "A cota de relay do servidor acabou. Por enquanto, só a conexão direta é possível."
            }
            Self::Unavailable => {
                "O relay não respondeu. A conexão direta continua possível; se ela falhar, tente de novo."
            }
        })
    }
}

/// Credencial temporária de relay, de um só participante.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Relay {
    /// Endereços, como `turn:host:porta?transport=udp`.
    pub urls: Vec<String>,
    /// Usuário temporário.
    pub username: String,
    /// Senha temporária.
    pub credential: String,
    /// Quanto ainda vale. Não estende a sessão.
    pub valid_for_ms: u64,
    /// Vazão que quem envia não deve passar.
    pub max_bits_per_second: u32,
    /// Pacotes por segundo que quem envia não deve passar.
    pub max_packets_per_second: u32,
}

impl std::fmt::Debug for Relay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Relay")
            .field("valid_for_ms", &self.valid_for_ms)
            .finish_non_exhaustive()
    }
}

/// Resposta sem conteúdo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Done {}

/// Por que o servidor recusou.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Refusal {
    /// Pedido fora do formato.
    Malformed,
    /// Falta o acesso, ou ele venceu ou foi retirado.
    Unauthenticated,
    /// Desafio vencido, já usado ou desconhecido.
    BadChallenge,
    /// A assinatura foi feita para outra origem.
    WrongOrigin,
    /// A chave é de quem diz ser, e não está registrada aqui.
    NotRegistered,
    /// Não existe, não é permitido ou não está presente. A resposta é a mesma, de propósito.
    NotAvailable,
    /// Rota desconhecida.
    UnknownRoute,
    /// Método não aceito nesta rota.
    WrongMethod,
    /// Número de sequência ou cursor fora de ordem.
    OutOfOrder,
    /// Corpo ou envelope grande demais.
    TooLarge,
    /// Corpo sem [`MEDIA_TYPE`].
    WrongMediaType,
    /// Pedidos demais, ou caixa cheia.
    TooMany,
    /// O servidor está encerrando.
    ShuttingDown,
    /// Código que esta versão não conhece.
    #[serde(other)]
    Unknown,
}

impl Refusal {
    /// Código HTTP correspondente.
    pub fn status(self) -> u16 {
        match self {
            Self::Malformed | Self::Unknown => 400,
            Self::Unauthenticated | Self::BadChallenge => 401,
            Self::WrongOrigin | Self::NotRegistered => 403,
            Self::NotAvailable | Self::UnknownRoute => 404,
            Self::WrongMethod => 405,
            Self::OutOfOrder => 409,
            Self::TooLarge => 413,
            Self::WrongMediaType => 415,
            Self::TooMany => 429,
            Self::ShuttingDown => 503,
        }
    }
}

/// Corpo de toda resposta de erro.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    /// Motivo.
    pub error: Refusal,
    /// Quanto esperar antes de repetir, quando repetir adianta.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_ms: Option<u64>,
}

impl From<Refusal> for Problem {
    fn from(error: Refusal) -> Self {
        Self {
            error,
            retry_after_ms: None,
        }
    }
}

/// Endereço de um sinalizador na forma em que os dois lados o assinam: `https`, nome e, se não for a
/// 443, a porta. Qualquer coisa além disso, como um caminho, não serve.
pub fn origin(text: &str) -> Option<String> {
    let url = Url::parse(text.trim()).ok()?;
    let bare = url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none()
        && url.username().is_empty()
        && url.password().is_none();
    (bare && url.scheme() == "https").then(|| url.origin().ascii_serialization())
}

/// Milissegundos inteiros, para baixo: um prazo nunca é anunciado maior do que é.
pub fn millis(duration: Duration) -> u64 {
    duration.as_millis().try_into().unwrap_or(u64::MAX)
}
