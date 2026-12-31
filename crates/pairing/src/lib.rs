//! Pareamento de dois computadores, sem internet nem serviço externo.
//!
//! Cada lado mostra uma ficha pública assinada: pela rede local, por QR ou por arquivo. Depois de
//! trocar as fichas, os dois calculam o mesmo número de segurança a partir das duas chaves. Quem
//! compara é a pessoa, nas duas telas. A confiança só vale depois que os **dois** lados confirmam, e
//! é na chave: nome e endereço são só pistas.

#![forbid(unsafe_code)]

mod store;

pub use store::{LanGrant, Peer, StoreError, TrustStore, replace_file};

use std::net::SocketAddr;
use std::time::Duration;

use data_encoding::BASE64URL_NOPAD;
use kkvm_identity::envelope::{self, EnvelopeError, MAX_ENVELOPE, Signed};
use kkvm_identity::{CLOCK_SKEW, Hash, Identity, Moment, PeerId, random, sha256};
use minicbor::{Decode, Encode};
use sha2::{Digest, Sha512};

/// Validade de uma ficha e de um pareamento em andamento.
pub const LIFETIME: Duration = Duration::from_secs(120);

/// Maior apelido aceito, em caracteres.
pub const MAX_NICKNAME: usize = 40;

const VERSION: u8 = 1;
const TEXT_PREFIX: &str = "kluserkvm1:";

/// Por que o pareamento não seguiu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairingError {
    /// Ficha fora do formato ou com assinatura inválida.
    Invalid(EnvelopeError),
    /// Texto que não é uma ficha.
    NotACard,
    /// Ficha de outra versão do programa.
    Version(u8),
    /// Passou do prazo.
    Expired,
    /// A ficha diz ter sido feita no futuro: os relógios divergem.
    ClockMismatch,
    /// É a ficha deste próprio computador.
    Myself,
    /// A confirmação é de outro pareamento.
    WrongPairing,
    /// O outro lado recusou.
    Refused,
}

impl std::fmt::Display for PairingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(why) => write!(f, "Ficha recusada: {why}."),
            Self::NotACard => f.write_str("Isto não é uma ficha do Kluser KVM."),
            Self::Version(_) => {
                f.write_str("A ficha é de outra versão do programa. Atualize os dois.")
            }
            Self::Expired => f.write_str("O prazo de dois minutos acabou. Comece de novo."),
            Self::ClockMismatch => {
                f.write_str("Os relógios dos dois computadores estão diferentes. Acerte-os.")
            }
            Self::Myself => f.write_str("Esta ficha é deste mesmo computador."),
            Self::WrongPairing => f.write_str("A confirmação não corresponde a este pareamento."),
            Self::Refused => f.write_str("O outro computador recusou o pareamento."),
        }
    }
}

impl std::error::Error for PairingError {}

impl From<EnvelopeError> for PairingError {
    fn from(error: EnvelopeError) -> Self {
        Self::Invalid(error)
    }
}

/// Apelido seguro para mostrar: sem controles, sem marcas que invertem a direção do texto e com
/// tamanho limitado. `None` se não sobrar nada.
pub fn clean_nickname(raw: &str) -> Option<String> {
    let hidden = |c: char| {
        (c.is_control() && !c.is_whitespace())
            || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}')
    };
    let visible: String = raw.chars().filter(|c| !hidden(*c)).collect();
    let words = visible.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = words.chars().take(MAX_NICKNAME).collect();
    let short = short.trim_end();
    (!short.is_empty()).then(|| short.to_owned())
}

/// Ficha pública de uma instalação.
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode)]
#[cbor(map)]
pub struct Card {
    #[n(1)]
    version: u8,
    /// Apelido escolhido pela pessoa. Não identifica nada.
    #[n(2)]
    pub nickname: String,
    #[cbor(n(3), with = "minicbor::bytes")]
    nonce: [u8; 16],
    #[n(4)]
    issued_at: u64,
    /// Endereço local, só como pista de conexão.
    #[n(5)]
    hint: Option<String>,
}

impl Signed for Card {
    const DOMAIN: &'static str = "kluser-kvm/ficha/v1";
}

impl Card {
    /// Ficha nova, válida por [`LIFETIME`].
    pub fn new(nickname: &str, hint: Option<SocketAddr>, now: Moment) -> Self {
        Self {
            version: VERSION,
            nickname: clean_nickname(nickname).unwrap_or_else(|| "Computador".into()),
            nonce: random(),
            issued_at: now.unix,
            hint: hint.map(|a| a.to_string()),
        }
    }

    /// Endereço sugerido, se for utilizável.
    pub fn hint(&self) -> Option<SocketAddr> {
        self.hint.as_deref()?.parse().ok()
    }
}

/// Texto para QR ou arquivo.
pub fn card_to_text(envelope: &[u8]) -> String {
    format!("{TEXT_PREFIX}{}", BASE64URL_NOPAD.encode(envelope))
}

/// Ficha a partir do texto de um QR ou arquivo.
pub fn card_from_text(text: &str) -> Result<Vec<u8>, PairingError> {
    let encoded = text
        .trim()
        .strip_prefix(TEXT_PREFIX)
        .filter(|t| t.len() <= MAX_ENVELOPE * 4 / 3 + 4)
        .ok_or(PairingError::NotACard)?;
    BASE64URL_NOPAD
        .decode(encoded.as_bytes())
        .map_err(|_| PairingError::NotACard)
}

/// Número que as duas pessoas comparam: 60 dígitos, igual nos dois computadores.
///
/// Cobre as duas chaves públicas completas. Alguém no meio do caminho teria de apresentar chaves
/// diferentes a cada lado, e os números não bateriam.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SafetyNumber([u32; 12]);

impl SafetyNumber {
    /// Número entre duas instalações. A ordem não importa.
    pub fn between(a: &PeerId, b: &PeerId) -> Self {
        let (first, second) = if a <= b { (a, b) } else { (b, a) };
        let digest = Sha512::new()
            .chain_update(b"kluser-kvm/numero-de-seguranca/v1")
            .chain_update(first)
            .chain_update(second)
            .finalize();
        let mut groups = [0; 12];
        for (group, bytes) in groups.iter_mut().zip(digest.as_chunks::<5>().0) {
            let value = bytes.iter().fold(0u64, |v, b| v << 8 | u64::from(*b));
            *group = (value % 100_000) as u32;
        }
        Self(groups)
    }

    /// Os doze grupos de cinco dígitos, para a interface organizar.
    pub fn groups(&self) -> [String; 12] {
        self.0.map(|g| format!("{g:05}"))
    }
}

impl std::fmt::Display for SafetyNumber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.groups().join(" "))
    }
}

/// Forma curta de uma chave, para distinguir computadores com o mesmo apelido. Não serve para
/// decidir confiança.
pub fn short_id(id: &PeerId) -> String {
    format!("{:02X}{:02X}-{:02X}{:02X}", id[0], id[1], id[2], id[3])
}

#[derive(Encode, Decode)]
#[cbor(map)]
struct Decision {
    #[cbor(n(1), with = "minicbor::bytes")]
    to: PeerId,
    /// Resumo da ficha de quem assina.
    #[cbor(n(2), with = "minicbor::bytes")]
    mine: Hash,
    /// Resumo da ficha recebida.
    #[cbor(n(3), with = "minicbor::bytes")]
    yours: Hash,
    #[n(4)]
    accept: bool,
}

impl Signed for Decision {
    const DOMAIN: &'static str = "kluser-kvm/pareamento/v1";
}

/// Pareamento em andamento, igual nos dois lados.
#[derive(Debug)]
pub struct Pairing {
    peer: PeerId,
    card: Card,
    number: SafetyNumber,
    mine: Hash,
    yours: Hash,
    deadline: Duration,
    here: bool,
    there: bool,
}

impl Pairing {
    /// Começa com as duas fichas já trocadas.
    pub fn begin(
        identity: &Identity,
        my_card: &[u8],
        their_card: &[u8],
        now: Moment,
    ) -> Result<Self, PairingError> {
        let (peer, card) = envelope::open_from_anyone::<Card>(their_card)?;
        if peer == identity.id() {
            return Err(PairingError::Myself);
        }
        if card.version != VERSION {
            return Err(PairingError::Version(card.version));
        }
        if card.issued_at > now.unix.saturating_add(CLOCK_SKEW) {
            return Err(PairingError::ClockMismatch);
        }
        let age = now.unix.saturating_sub(card.issued_at);
        if age > LIFETIME.as_secs() + CLOCK_SKEW {
            return Err(PairingError::Expired);
        }
        let card = Card {
            nickname: clean_nickname(&card.nickname).unwrap_or_else(|| "Computador".into()),
            ..card
        };
        Ok(Self {
            peer,
            number: SafetyNumber::between(&identity.id(), &peer),
            card,
            mine: sha256(my_card),
            yours: sha256(their_card),
            deadline: now.mono + LIFETIME,
            here: false,
            there: false,
        })
    }

    /// Chave do outro computador.
    pub fn peer(&self) -> PeerId {
        self.peer
    }

    /// Ficha do outro computador.
    pub fn card(&self) -> &Card {
        &self.card
    }

    /// Número a comparar nas duas telas.
    pub fn number(&self) -> SafetyNumber {
        self.number
    }

    /// Instante em que o pareamento vence.
    pub fn deadline(&self) -> Duration {
        self.deadline
    }

    /// Se a pessoa deste computador já confirmou.
    pub fn confirmed_here(&self) -> bool {
        self.here
    }

    /// Se a pessoa do outro computador já confirmou.
    pub fn confirmed_there(&self) -> bool {
        self.there
    }

    fn on_time(&self, now: Moment) -> Result<(), PairingError> {
        if now.mono >= self.deadline {
            return Err(PairingError::Expired);
        }
        Ok(())
    }

    /// Registra a decisão tomada neste computador e devolve a mensagem para o outro.
    pub fn decide_here(
        &mut self,
        identity: &Identity,
        accept: bool,
        now: Moment,
    ) -> Result<Vec<u8>, PairingError> {
        self.on_time(now)?;
        self.here = accept;
        Ok(envelope::seal(
            identity,
            &Decision {
                to: self.peer,
                mine: self.mine,
                yours: self.yours,
                accept,
            },
        ))
    }

    /// Recebe a decisão do outro computador.
    pub fn decided_there(
        &mut self,
        identity: &Identity,
        message: &[u8],
        now: Moment,
    ) -> Result<(), PairingError> {
        self.on_time(now)?;
        let decision: Decision = envelope::open(message, &self.peer)?;
        // A mensagem precisa falar destas mesmas duas fichas, vistas pelo outro lado.
        if decision.to != identity.id()
            || decision.mine != self.yours
            || decision.yours != self.mine
        {
            return Err(PairingError::WrongPairing);
        }
        if !decision.accept {
            return Err(PairingError::Refused);
        }
        self.there = true;
        Ok(())
    }

    /// O par confiável, só depois das duas confirmações e dentro do prazo.
    pub fn finish(&self, now: Moment) -> Option<Peer> {
        (self.here && self.there && self.on_time(now).is_ok()).then(|| Peer {
            id: self.peer,
            nickname: self.card.nickname.clone(),
            hint: self.card.hint(),
            paired_at: now.unix,
        })
    }
}

/// Resultado da troca por QR ou arquivo, em que não há canal para a confirmação do outro lado. Cada
/// pessoa confirma no próprio computador, e a conexão só funciona quando os dois tiverem feito isso,
/// porque cada lado exige a chave do outro.
pub fn accept_offline(pairing: &Pairing, now: Moment) -> Result<Peer, PairingError> {
    pairing.on_time(now)?;
    if !pairing.here {
        return Err(PairingError::WrongPairing);
    }
    Ok(Peer {
        id: pairing.peer,
        nickname: pairing.card.nickname.clone(),
        hint: pairing.card.hint(),
        paired_at: now.unix,
    })
}
