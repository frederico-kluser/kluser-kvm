//! Sinalização direta na rede local.
//!
//! Quem recebe abre uma porta HTTPS **somente** na interface escolhida e **somente** enquanto está em
//! modo de recepção. Quem controla se conecta a ela e troca os envelopes assinados que abrem a sessão.
//! Não há servidor nem internet no caminho.
//!
//! O TLS é o 1.3, e no lugar de certificados cada ponta apresenta a chave pública da própria
//! instalação (RFC 7250). Quem controla só continua se a chave for a do par escolhido, e verifica isso
//! **antes** de mostrar a sua. Quem recebe só aceita chaves pareadas, ou qualquer uma durante um
//! pareamento, quando quem garante a identidade é o número comparado pelas pessoas.
//!
//! Este crate não interpreta os envelopes. Quem o usa os confere em `kkvm-signaling-protocol`.

#![forbid(unsafe_code)]

mod client;
mod host;
mod tls;

pub use client::{Client, Expect, LanError};
pub use host::{Admission, Host, Reply, Request};

use std::time::Duration;

/// Porta sugerida. Se estiver ocupada, outra livre é usada e anunciada.
pub const PORT: u16 = 19446;

/// Maior corpo em qualquer direção: um envelope e folga.
pub const MAX_BODY: usize = kkvm_identity::envelope::MAX_ENVELOPE + 1024;

/// Tempo para uma pessoa decidir, mais a folga da rede.
const DECISION: Duration = Duration::from_secs(125);

/// Tempo para o que não depende de uma pessoa.
const PROMPT: Duration = Duration::from_secs(5);

/// Assunto de um pedido.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Topic {
    /// Fichas públicas, no começo de um pareamento.
    Pair,
    /// Decisão sobre o número de segurança.
    Decide,
    /// Convite para uma sessão.
    Invite,
    /// Proposta de conexão.
    Offer,
    /// Desistência.
    Cancel,
}

impl Topic {
    const ALL: [Self; 5] = [
        Self::Pair,
        Self::Decide,
        Self::Invite,
        Self::Offer,
        Self::Cancel,
    ];

    fn path(self) -> &'static str {
        match self {
            Self::Pair => "/v1/pair",
            Self::Decide => "/v1/pair/decision",
            Self::Invite => "/v1/invite",
            Self::Offer => "/v1/offer",
            Self::Cancel => "/v1/cancel",
        }
    }

    /// Se vale para quem ainda não é um par.
    fn for_strangers(self) -> bool {
        matches!(self, Self::Pair | Self::Decide)
    }

    fn patience(self) -> Duration {
        match self {
            Self::Decide | Self::Invite => DECISION,
            Self::Pair | Self::Offer | Self::Cancel => PROMPT * 2,
        }
    }
}
