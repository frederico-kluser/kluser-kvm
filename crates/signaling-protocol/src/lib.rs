//! Negociação de uma sessão, assinada de ponta a ponta.
//!
//! ```text
//! A (controla)                         B (recebe)
//!   Invite  ───────────────────────────▶  a pessoa em B decide
//!   ◀───────────────────────────  Grant   (ou Refusal)
//!   Offer   ───────────────────────────▶
//!   ◀──────────────────────────  Answer
//! ```
//!
//! Cada mensagem carrega o resumo da anterior, então a última assinatura cobre a conversa inteira:
//! desafios das duas pontas, permissões, geração e as duas descrições de conexão, com os resumos dos
//! certificados do transporte. Quem está no meio, inclusive o sinalizador, pode atrasar ou descartar,
//! e não consegue alterar, trocar o destino, reaproveitar ou ampliar uma permissão.
//!
//! Cada etapa consome a anterior. Uma resposta repetida não encontra mais quem a aceite. O contrato
//! está em `docs/sinalizacao.md`.

#![forbid(unsafe_code)]

mod messages;
#[cfg(test)]
mod vectors;

use std::collections::VecDeque;
use std::time::Duration;

pub use kkvm_identity::envelope::EnvelopeError;
pub use kkvm_session::Grants;
pub use messages::{MAX_SDP, RefusalReason, Route, Sdp, SessionId};

use kkvm_identity::envelope::{claimed_signer, open, seal};
use kkvm_identity::{CLOCK_SKEW, Hash, Identity, Moment, PeerId, random, sha256};
use messages::{Answer, Cancel, Grant, Invite, Offer, Permissions, Refusal};

/// Versão da negociação e do protocolo de entrada que ela combina.
pub const PROTOCOL: u8 = 1;

/// Tempo para a pessoa em B decidir.
pub const INVITE_LIFETIME: Duration = Duration::from_secs(120);

/// Tempo entre a decisão e a conexão aberta.
pub const SETUP_LIFETIME: Duration = Duration::from_secs(30);

/// Por que a negociação não seguiu. Toda falha encerra a tentativa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NegotiationError {
    /// Mensagem fora do formato, de outro computador ou alterada.
    Envelope(EnvelopeError),
    /// Quem assinou não é um computador pareado.
    UnknownPeer,
    /// A mensagem é para outro destino.
    WrongDestination,
    /// A mensagem é de outra sessão, repetida ou fora de ordem.
    WrongSession,
    /// Passou do prazo.
    Expired,
    /// Os relógios divergem demais para saber se o convite é recente.
    ClockMismatch,
    /// Versão incompatível.
    Version(u8),
    /// Pediu nada, ou recebeu mais do que pediu.
    Permissions,
    /// Descrição de conexão vazia ou grande demais.
    Description,
}

impl std::fmt::Display for NegotiationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Envelope(why) => write!(f, "Negociação recusada: {why}."),
            Self::UnknownPeer => f.write_str("Este computador não está pareado."),
            Self::WrongDestination => f.write_str("O convite é para outro computador."),
            Self::WrongSession => f.write_str("A mensagem é de outra sessão."),
            Self::Expired => f.write_str("O prazo da negociação acabou."),
            Self::ClockMismatch => {
                f.write_str("Os relógios dos dois computadores estão diferentes. Acerte-os.")
            }
            Self::Version(_) => {
                f.write_str("O outro computador usa uma versão incompatível. Atualize os dois.")
            }
            Self::Permissions => f.write_str("As permissões da negociação não conferem."),
            Self::Description => f.write_str("A descrição da conexão é inválida."),
        }
    }
}

impl std::error::Error for NegotiationError {}

impl From<EnvelopeError> for NegotiationError {
    fn from(error: EnvelopeError) -> Self {
        Self::Envelope(error)
    }
}

/// O que as duas pontas combinaram. Só existe depois de conferidas todas as assinaturas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agreement {
    /// Sessão.
    pub session: SessionId,
    /// Par.
    pub peer: PeerId,
    /// Geração do controle, usada em todos os pacotes de entrada.
    pub generation: u32,
    /// O que B permitiu.
    pub grants: Grants,
    /// Caminho combinado.
    pub route: Route,
    /// Descrição de conexão do par.
    pub remote: Sdp,
}

/// Dados que atravessam a negociação dos dois lados.
#[derive(Debug)]
struct Thread {
    session: SessionId,
    peer: PeerId,
    route: Route,
    /// Resumo da última mensagem da conversa.
    last: Hash,
    deadline: Duration,
}

impl Thread {
    /// Confere destino, sessão, encadeamento e prazo de uma mensagem já autenticada.
    fn check(
        &self,
        me: &Identity,
        to: &PeerId,
        session: &SessionId,
        previous: &Hash,
        now: Moment,
    ) -> Result<(), NegotiationError> {
        if now.mono >= self.deadline {
            return Err(NegotiationError::Expired);
        }
        if *to != me.id() {
            return Err(NegotiationError::WrongDestination);
        }
        if *session != self.session || *previous != self.last {
            return Err(NegotiationError::WrongSession);
        }
        Ok(())
    }
}

/// A enviou o convite e espera a decisão de B.
#[derive(Debug)]
pub struct Inviting {
    thread: Thread,
    wants: Grants,
}

/// Resposta de B a um convite.
#[derive(Debug)]
pub enum Reply {
    /// Autorizado, com o que foi permitido.
    Granted(Granted),
    /// Recusado.
    Refused(RefusalReason),
}

impl Inviting {
    /// Convida `peer`, dizendo o que se quer fazer lá.
    pub fn new(
        me: &Identity,
        peer: PeerId,
        wants: Grants,
        route: Route,
        now: Moment,
    ) -> Result<(Self, Vec<u8>), NegotiationError> {
        if !wants.input && !wants.video {
            return Err(NegotiationError::Permissions);
        }
        let invite = Invite {
            protocol: PROTOCOL,
            session: SessionId(random()),
            to: peer,
            nonce: random(),
            wants: Permissions::from(wants),
            route,
            issued_at: now.unix,
        };
        let bytes = seal(me, &invite);
        let thread = Thread {
            session: invite.session,
            peer,
            route,
            last: sha256(&bytes),
            deadline: now.mono + INVITE_LIFETIME,
        };
        Ok((Self { thread, wants }, bytes))
    }

    /// Sessão em negociação.
    pub fn session(&self) -> SessionId {
        self.thread.session
    }

    /// Recebe a decisão de B.
    pub fn reply(
        self,
        me: &Identity,
        bytes: &[u8],
        now: Moment,
    ) -> Result<Reply, NegotiationError> {
        let mut thread = self.thread;
        let grant: Grant = match open(bytes, &thread.peer) {
            Ok(grant) => grant,
            // Uma recusa é assinada para outro fim, então nunca se confunde com autorização.
            Err(EnvelopeError::BadSignature) => {
                let refusal: Refusal = open(bytes, &thread.peer)?;
                thread.check(me, &refusal.to, &refusal.session, &refusal.previous, now)?;
                return Ok(Reply::Refused(refusal.reason));
            }
            Err(error) => return Err(error.into()),
        };
        thread.check(me, &grant.to, &grant.session, &grant.previous, now)?;
        let grants = Grants::from(grant.granted);
        let excess = (grants.input && !self.wants.input) || (grants.video && !self.wants.video);
        if excess || (!grants.input && !grants.video) {
            return Err(NegotiationError::Permissions);
        }
        thread.last = sha256(bytes);
        thread.deadline = now.mono + SETUP_LIFETIME;
        Ok(Reply::Granted(Granted { thread, grants }))
    }
}

/// A foi autorizado e ainda não propôs a conexão.
#[derive(Debug)]
pub struct Granted {
    thread: Thread,
    grants: Grants,
}

impl Granted {
    /// O que B permitiu.
    pub fn grants(&self) -> Grants {
        self.grants
    }

    /// Caminho combinado.
    pub fn route(&self) -> Route {
        self.thread.route
    }

    /// Propõe a conexão.
    pub fn offer(
        self,
        me: &Identity,
        generation: u32,
        local: Sdp,
    ) -> Result<(Offering, Vec<u8>), NegotiationError> {
        local.check()?;
        let mut thread = self.thread;
        let bytes = seal(
            me,
            &Offer {
                session: thread.session,
                to: thread.peer,
                previous: thread.last,
                generation,
                granted: Permissions::from(self.grants),
                sdp: local,
            },
        );
        thread.last = sha256(&bytes);
        let offering = Offering {
            thread,
            grants: self.grants,
            generation,
        };
        Ok((offering, bytes))
    }
}

/// A propôs a conexão e espera a resposta.
#[derive(Debug)]
pub struct Offering {
    thread: Thread,
    grants: Grants,
    generation: u32,
}

impl Offering {
    /// Recebe a resposta de B e fecha o acordo.
    pub fn answer(
        self,
        me: &Identity,
        bytes: &[u8],
        now: Moment,
    ) -> Result<Agreement, NegotiationError> {
        let answer: Answer = open(bytes, &self.thread.peer)?;
        self.thread
            .check(me, &answer.to, &answer.session, &answer.previous, now)?;
        if answer.generation != self.generation || Grants::from(answer.granted) != self.grants {
            return Err(NegotiationError::Permissions);
        }
        answer.sdp.check()?;
        Ok(Agreement {
            session: self.thread.session,
            peer: self.thread.peer,
            generation: self.generation,
            grants: self.grants,
            route: self.thread.route,
            remote: answer.sdp,
        })
    }
}

/// Sessões já vistas, para que um convite repetido não volte a incomodar a pessoa.
#[derive(Debug, Default)]
pub struct Seen(VecDeque<(SessionId, Duration)>);

impl Seen {
    const MAX: usize = 256;

    /// Marca a sessão. `false` se ela já tinha aparecido.
    fn first_time(&mut self, session: SessionId, now: Duration) -> bool {
        // Guarda por mais tempo do que um convite pode ser considerado recente.
        let keep = INVITE_LIFETIME + Duration::from_secs(2 * CLOCK_SKEW);
        while self
            .0
            .front()
            .is_some_and(|(_, at)| now.saturating_sub(*at) > keep || self.0.len() >= Self::MAX)
        {
            self.0.pop_front();
        }
        if self.0.iter().any(|(known, _)| *known == session) {
            return false;
        }
        self.0.push_back((session, now));
        true
    }
}

/// B recebeu um convite válido e a pessoa ainda não decidiu.
#[derive(Debug)]
pub struct Invited {
    thread: Thread,
    wants: Grants,
}

impl Invited {
    /// Confere um convite. `trusted` diz se uma chave está pareada.
    pub fn open(
        me: &Identity,
        bytes: &[u8],
        trusted: impl Fn(&PeerId) -> bool,
        seen: &mut Seen,
        now: Moment,
    ) -> Result<Self, NegotiationError> {
        let peer = claimed_signer(bytes).ok_or(EnvelopeError::Malformed)?;
        if !trusted(&peer) {
            return Err(NegotiationError::UnknownPeer);
        }
        let invite: Invite = open(bytes, &peer)?;
        if invite.protocol != PROTOCOL {
            return Err(NegotiationError::Version(invite.protocol));
        }
        if invite.to != me.id() {
            return Err(NegotiationError::WrongDestination);
        }
        if invite.issued_at > now.unix.saturating_add(CLOCK_SKEW) {
            return Err(NegotiationError::ClockMismatch);
        }
        if now.unix.saturating_sub(invite.issued_at) > INVITE_LIFETIME.as_secs() + CLOCK_SKEW {
            return Err(NegotiationError::Expired);
        }
        let wants = Grants::from(invite.wants);
        if !wants.input && !wants.video {
            return Err(NegotiationError::Permissions);
        }
        if !seen.first_time(invite.session, now.mono) {
            return Err(NegotiationError::WrongSession);
        }
        Ok(Self {
            thread: Thread {
                session: invite.session,
                peer,
                route: invite.route,
                last: sha256(bytes),
                deadline: now.mono + INVITE_LIFETIME,
            },
            wants,
        })
    }

    /// Quem convida.
    pub fn peer(&self) -> PeerId {
        self.thread.peer
    }

    /// Sessão em negociação.
    pub fn session(&self) -> SessionId {
        self.thread.session
    }

    /// O que foi pedido.
    pub fn wants(&self) -> Grants {
        self.wants
    }

    /// Caminho pedido.
    pub fn route(&self) -> Route {
        self.thread.route
    }

    /// Quando o convite vence.
    pub fn deadline(&self) -> Duration {
        self.thread.deadline
    }

    /// Autoriza, no máximo, o que foi pedido.
    pub fn grant(
        self,
        me: &Identity,
        grants: Grants,
        now: Moment,
    ) -> Result<(AwaitingOffer, Vec<u8>), NegotiationError> {
        let mut thread = self.thread;
        if now.mono >= thread.deadline {
            return Err(NegotiationError::Expired);
        }
        let grants = Grants {
            input: grants.input && self.wants.input,
            video: grants.video && self.wants.video,
        };
        if !grants.input && !grants.video {
            return Err(NegotiationError::Permissions);
        }
        let bytes = seal(
            me,
            &Grant {
                session: thread.session,
                to: thread.peer,
                previous: thread.last,
                nonce: random(),
                granted: Permissions::from(grants),
            },
        );
        thread.last = sha256(&bytes);
        thread.deadline = now.mono + SETUP_LIFETIME;
        Ok((AwaitingOffer { thread, grants }, bytes))
    }

    /// Recusa.
    pub fn refuse(self, me: &Identity, reason: RefusalReason) -> Vec<u8> {
        seal(
            me,
            &Refusal {
                session: self.thread.session,
                to: self.thread.peer,
                previous: self.thread.last,
                reason,
            },
        )
    }
}

/// B autorizou e espera a proposta de conexão.
#[derive(Debug)]
pub struct AwaitingOffer {
    thread: Thread,
    grants: Grants,
}

impl AwaitingOffer {
    /// Recebe a proposta.
    pub fn offer(
        self,
        me: &Identity,
        bytes: &[u8],
        now: Moment,
    ) -> Result<Offered, NegotiationError> {
        let mut thread = self.thread;
        let offer: Offer = open(bytes, &thread.peer)?;
        thread.check(me, &offer.to, &offer.session, &offer.previous, now)?;
        if Grants::from(offer.granted) != self.grants {
            return Err(NegotiationError::Permissions);
        }
        offer.sdp.check()?;
        thread.last = sha256(bytes);
        Ok(Offered {
            agreement: Agreement {
                session: thread.session,
                peer: thread.peer,
                generation: offer.generation,
                grants: self.grants,
                route: thread.route,
                remote: offer.sdp,
            },
            last: thread.last,
        })
    }
}

/// B recebeu a proposta e ainda não respondeu.
#[derive(Debug)]
pub struct Offered {
    agreement: Agreement,
    last: Hash,
}

impl Offered {
    /// O que foi combinado até aqui, com a descrição de A.
    pub fn agreement(&self) -> &Agreement {
        &self.agreement
    }

    /// Responde e fecha o acordo.
    pub fn answer(
        self,
        me: &Identity,
        local: Sdp,
    ) -> Result<(Agreement, Vec<u8>), NegotiationError> {
        local.check()?;
        let bytes = seal(
            me,
            &Answer {
                session: self.agreement.session,
                to: self.agreement.peer,
                previous: self.last,
                generation: self.agreement.generation,
                granted: Permissions::from(self.agreement.grants),
                sdp: local,
            },
        );
        Ok((self.agreement, bytes))
    }
}

/// Desistência assinada, válida em qualquer etapa anterior à conexão.
pub fn cancel(me: &Identity, peer: PeerId, session: SessionId) -> Vec<u8> {
    seal(me, &Cancel { session, to: peer })
}

/// Confere uma desistência de `peer` sobre `session`.
pub fn is_cancel(me: &Identity, peer: &PeerId, session: SessionId, bytes: &[u8]) -> bool {
    open::<Cancel>(bytes, peer).is_ok_and(|c| c.session == session && c.to == me.id())
}
