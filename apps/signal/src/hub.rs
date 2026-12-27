//! Núcleo do sinalizador: quem entrou, quem está visível, as caixas e as sessões.
//!
//! Tudo aqui é memória e regra. O instante vem de fora, e nada espera, abre arquivo ou usa rede. Cada
//! operação começa descartando o que venceu, então um prazo vale mesmo que ninguém passe para varrer.
//!
//! Quem pergunta por algo que não é seu recebe sempre [`Refusal::NotAvailable`], exista ou não.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::time::Duration;

use kkvm_identity::envelope::{claimed_signer, open_from_anyone};
use kkvm_identity::{Hash, Moment, PeerId, random, sha256};
use kkvm_signal_api::{
    ACCESS_LIFETIME, ANSWER_LIFETIME, Blob, CHALLENGE_LIFETIME, Incoming, LEASE, Lease, Login,
    MAX_ACCEPTS, MAX_BATCH, MAX_ENVELOPE, MAX_SEQUENCE, MESSAGE_LIFETIME, Outgoing, Problem,
    RELAY_LIFETIME, RELAY_MAX_BITS_PER_SECOND, RELAY_MAX_PACKETS_PER_SECOND, Refusal, Relay,
    RelayStatus, SESSION_LIMIT, START_LIFETIME, VERSION, VISIBILITY, millis,
};

use crate::relay::Credential;

/// Identificador de sessão.
pub type SessionId = [u8; 16];

/// Sessões abertas ao mesmo tempo por uma instalação, somando convites sem resposta.
pub const MAX_SESSIONS: usize = 4;
/// Envelopes à espera de um mesmo destinatário.
pub const MAX_INBOX: usize = 32;
/// Espera antes de pedir outra credencial ao provedor depois de uma falha.
const RELAY_RETRY: Duration = Duration::from_secs(10);

/// Quem pode o quê, segundo quem administra.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Admission {
    installations: BTreeSet<PeerId>,
    pairs: BTreeSet<(PeerId, PeerId)>,
    /// Se novas credenciais de relay podem ser emitidas.
    pub relay: bool,
}

impl Admission {
    /// Lista vazia.
    pub fn new(relay: bool) -> Self {
        Self {
            relay,
            ..Self::default()
        }
    }

    /// Admite uma instalação.
    pub fn admit(&mut self, id: PeerId) {
        self.installations.insert(id);
    }

    /// Permite que duas instalações se encontrem.
    pub fn allow(&mut self, a: PeerId, b: PeerId) {
        self.pairs.insert((a.min(b), a.max(b)));
    }

    fn admits(&self, id: &PeerId) -> bool {
        self.installations.contains(id)
    }

    fn allows(&self, a: &PeerId, b: &PeerId) -> bool {
        self.admits(a) && self.admits(b) && self.pairs.contains(&(*a.min(b), *a.max(b)))
    }
}

/// Limites de emissão de relay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RelayRules {
    /// Há um provedor configurado.
    pub configured: bool,
    /// Credenciais por mês, somando todos.
    pub per_month: u32,
    /// Credenciais por dia, para cada instalação.
    pub per_day: u32,
}

/// Credenciais pedidas ao provedor em um mês. É o único número que sobrevive a um reinício.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    /// Ano e mês, como `202612`.
    pub month: u32,
    /// Pedidos feitos, inclusive os que falharam.
    pub issued: u32,
}

/// O que fazer com um pedido de relay.
#[derive(Debug, PartialEq, Eq)]
pub enum RelayStep {
    /// Responder agora.
    Answer(RelayStatus, Option<Relay>),
    /// Gravar o uso, pedir ao provedor e devolver o resultado em [`Hub::relay_issued`].
    Issue(Usage),
    /// Outro pedido igual está em andamento.
    Wait,
}

/// Deixa passar uma rajada e depois um ritmo.
struct Bucket {
    per_second: f64,
    burst: f64,
    level: f64,
    at: Duration,
}

impl Bucket {
    fn new(per_second: f64, burst: f64, now: Duration) -> Self {
        Self {
            per_second,
            burst,
            level: burst,
            at: now,
        }
    }

    fn take(&mut self, now: Duration) -> Result<(), Problem> {
        let earned = now.saturating_sub(self.at).as_secs_f64() * self.per_second;
        self.level = (self.level + earned).min(self.burst);
        self.at = now;
        if self.level < 1.0 {
            let wait = Duration::from_secs_f64((1.0 - self.level) / self.per_second);
            return Err(Problem {
                error: Refusal::TooMany,
                retry_after_ms: Some(millis(wait) + 1),
            });
        }
        self.level -= 1.0;
        Ok(())
    }
}

/// Uma instalação que entrou.
struct Member {
    /// Resumo do acesso vigente. O acesso em si não fica guardado.
    access: Hash,
    access_until: Duration,
    accepts: HashSet<PeerId>,
    visible_until: Duration,
    inbox: VecDeque<Letter>,
    cursor: u64,
    /// Busca de mensagens em curso. Uma nova encerra a anterior.
    poll: u64,
    logins: Bucket,
    requests: Bucket,
    openings: Bucket,
}

struct Letter {
    until: Duration,
    message: Incoming,
}

struct Session {
    sides: [Side; 2],
    stage: Stage,
}

enum Stage {
    /// Só quem convidou falou.
    Invited { until: Duration },
    /// Os dois falaram, e ninguém renovou ainda.
    Answered { until: Duration },
    /// Alguém renovou. `ends` não muda mais.
    Running { ends: Duration },
}

struct Side {
    id: PeerId,
    sequence: u32,
    last: Hash,
    /// Só conta depois da primeira renovação de qualquer um dos dois.
    lease: Duration,
    relay: Slot,
}

enum Slot {
    Empty,
    Issuing,
    Failed {
        until: Duration,
    },
    Ready {
        until: Duration,
        credential: Credential,
    },
}

impl Side {
    fn new(id: PeerId) -> Self {
        Self {
            id,
            sequence: 0,
            last: Hash::default(),
            lease: Duration::ZERO,
            relay: Slot::Empty,
        }
    }
}

impl Session {
    /// A sessão acaba no primeiro prazo que vencer, de qualquer um dos lados. Quem deixou de renovar
    /// não volta: seria preciso outro convite.
    fn deadline(&self) -> Duration {
        match self.stage {
            Stage::Invited { until } | Stage::Answered { until } => until,
            Stage::Running { ends } => {
                let [a, b] = &self.sides;
                ends.min(a.lease).min(b.lease)
            }
        }
    }

    fn has(&self, id: &PeerId) -> bool {
        self.sides.iter().any(|side| side.id == *id)
    }

    /// O lado de `me` e a chave do outro.
    fn sides_of(&mut self, me: &PeerId) -> Option<(&mut Side, PeerId)> {
        let [a, b] = &mut self.sides;
        if a.id == *me {
            Some((a, b.id))
        } else if b.id == *me {
            Some((b, a.id))
        } else {
            None
        }
    }
}

/// Estado do sinalizador.
pub struct Hub {
    origin: String,
    admission: Admission,
    rules: RelayRules,
    usage: Usage,
    daily: HashMap<PeerId, (u64, u32)>,
    anonymous: Bucket,
    challenges: HashMap<[u8; 32], Duration>,
    members: HashMap<PeerId, Member>,
    sessions: HashMap<SessionId, Session>,
    /// Usuários de relay que não servem mais a ninguém.
    revocations: Vec<String>,
    ended: u64,
}

impl Hub {
    /// Servidor vazio. `origin` é o endereço que as instalações usam.
    pub fn new(origin: &str, admission: Admission, rules: RelayRules, usage: Usage) -> Self {
        Self {
            origin: origin.to_owned(),
            admission,
            rules,
            usage,
            daily: HashMap::new(),
            anonymous: Bucket::new(20.0, 100.0, Duration::ZERO),
            challenges: HashMap::new(),
            members: HashMap::new(),
            sessions: HashMap::new(),
            revocations: Vec::new(),
            ended: 0,
        }
    }

    /// Descarta tudo o que venceu.
    pub fn expire(&mut self, now: Moment) {
        let now = now.mono;
        self.challenges.retain(|_, until| now < *until);
        self.end_sessions(|_, session| session.deadline() <= now);
        let sessions = &self.sessions;
        self.members.retain(|id, member| {
            member.inbox.retain(|letter| now < letter.until);
            now < member.access_until.max(member.visible_until)
                || sessions.values().any(|session| session.has(id))
        });
    }

    /// Troca a lista de quem administra e diz se ela mudou. Quem saiu perde o acesso, a presença, as
    /// mensagens e as sessões na mesma hora.
    pub fn set_admission(&mut self, admission: Admission) -> bool {
        if self.admission == admission {
            return false;
        }
        self.end_sessions(|_, s| !admission.allows(&s.sides[0].id, &s.sides[1].id));
        self.members.retain(|id, member| {
            let keep = |letter: &Letter| admission.allows(id, &letter.message.from);
            member.inbox.retain(keep);
            admission.admits(id)
        });
        self.admission = admission;
        true
    }

    fn end_sessions(&mut self, over: impl Fn(&SessionId, &Session) -> bool) {
        let ended = self.sessions.extract_if(|id, session| over(id, session));
        for (_, session) in ended {
            self.ended += 1;
            for side in session.sides {
                if let Slot::Ready { credential, .. } = side.relay {
                    self.revocations.push(credential.username);
                }
            }
        }
    }

    /// Usuários de relay a revogar no provedor. Cada um sai daqui uma vez.
    pub fn take_revocations(&mut self) -> Vec<String> {
        std::mem::take(&mut self.revocations)
    }

    /// Quantas instalações, sessões abertas e sessões já encerradas.
    pub fn totals(&self) -> (usize, usize, u64) {
        (self.members.len(), self.sessions.len(), self.ended)
    }

    // Entrada -------------------------------------------------------------------------------------

    /// Desafio novo, para quem ainda não se identificou.
    pub fn challenge(&mut self, now: Moment) -> Result<[u8; 32], Problem> {
        self.expire(now);
        self.anonymous.take(now.mono)?;
        let challenge = random();
        self.challenges
            .insert(challenge, now.mono + CHALLENGE_LIFETIME);
        Ok(challenge)
    }

    /// Confere um desafio assinado e devolve o acesso, que substitui o anterior.
    ///
    /// Só quem prova ter a chave descobre se ela está registrada.
    pub fn login(&mut self, envelope: &[u8], now: Moment) -> Result<[u8; 32], Problem> {
        self.expire(now);
        self.anonymous.take(now.mono)?;
        let (id, login) = open_from_anyone::<Login>(envelope).map_err(|_| Refusal::Malformed)?;
        if login.version != VERSION {
            return Err(Refusal::Malformed.into());
        }
        let challenge: [u8; 32] = login
            .challenge
            .try_into()
            .map_err(|_| Refusal::BadChallenge)?;
        // Sai da lista antes de qualquer outra decisão: um desafio só serve uma vez.
        self.challenges
            .remove(&challenge)
            .ok_or(Refusal::BadChallenge)?;
        if login.origin != self.origin {
            return Err(Refusal::WrongOrigin.into());
        }
        if !self.admission.admits(&id) {
            return Err(Refusal::NotRegistered.into());
        }
        let member = self.members.entry(id).or_insert_with(|| Member {
            access: Hash::default(),
            access_until: Duration::ZERO,
            accepts: HashSet::new(),
            visible_until: Duration::ZERO,
            inbox: VecDeque::new(),
            // Sempre à frente de qualquer cursor já dado a esta instalação, inclusive antes de um
            // reinício, e sem contar a ela quanto as outras conversam. Cabe em 53 bits.
            cursor: now.unix << 20,
            poll: 0,
            logins: Bucket::new(0.1, 10.0, now.mono),
            requests: Bucket::new(10.0, 40.0, now.mono),
            openings: Bucket::new(0.2, 10.0, now.mono),
        });
        member.logins.take(now.mono)?;
        let access = random::<32>();
        member.access = sha256(&access);
        member.access_until = now.mono + ACCESS_LIFETIME;
        Ok(access)
    }

    /// De quem é este acesso.
    pub fn caller(&mut self, access: &[u8], now: Moment) -> Result<PeerId, Problem> {
        self.expire(now);
        let hash = sha256(access);
        let (id, member) = self
            .members
            .iter_mut()
            .find(|(_, member)| member.access == hash && now.mono < member.access_until)
            .ok_or(Refusal::Unauthenticated)?;
        member.requests.take(now.mono)?;
        Ok(*id)
    }

    fn member(&mut self, me: &PeerId) -> Result<&mut Member, Problem> {
        Ok(self.members.get_mut(me).ok_or(Refusal::Unauthenticated)?)
    }

    // Presença ------------------------------------------------------------------------------------

    /// Diz quem se aceita e abre ou fecha a visibilidade. Devolve quanto ela ainda dura.
    pub fn announce(
        &mut self,
        me: &PeerId,
        accepts: &[PeerId],
        visible: bool,
        now: Moment,
    ) -> Result<Duration, Problem> {
        self.expire(now);
        if accepts.len() > MAX_ACCEPTS {
            return Err(Refusal::TooLarge.into());
        }
        let lasts = if visible { VISIBILITY } else { Duration::ZERO };
        let member = self.member(me)?;
        member.accepts = accepts.iter().copied().collect();
        member.visible_until = now.mono + lasts;
        // Deixar de aceitar alguém também encerra o que havia com ele.
        self.end_sessions(|_, session| {
            session.has(me)
                && !session
                    .sides
                    .iter()
                    .all(|side| side.id == *me || accepts.contains(&side.id))
        });
        Ok(lasts)
    }

    /// Se `me` enxerga `other`: os dois permitidos por quem administra, cada um aceitando o outro, e
    /// `other` com a visibilidade aberta.
    fn sees(&self, me: &PeerId, other: &PeerId, now: Moment) -> bool {
        let accepts = |a: &PeerId, b: &PeerId| {
            let member = self.members.get(a);
            member.is_some_and(|member| member.accepts.contains(b))
        };
        self.admission.allows(me, other)
            && accepts(me, other)
            && accepts(other, me)
            && self.members[other].visible_until > now.mono
    }

    /// Pares visíveis, em ordem de chave.
    pub fn peers(&mut self, me: &PeerId, now: Moment) -> Vec<PeerId> {
        self.expire(now);
        let everyone = self.members.keys().copied();
        let mut peers: Vec<_> = everyone.filter(|p| self.sees(me, p, now)).collect();
        peers.sort_unstable();
        peers
    }

    // Mensagens -----------------------------------------------------------------------------------

    /// Põe um envelope na caixa do destinatário. A primeira mensagem abre a sessão, e só alcança
    /// quem está visível.
    pub fn post(&mut self, me: &PeerId, message: Outgoing, now: Moment) -> Result<(), Problem> {
        self.expire(now);
        let Outgoing {
            session: id,
            to,
            sequence,
            envelope: Blob(envelope),
        } = message;
        if envelope.len() > MAX_ENVELOPE {
            return Err(Refusal::TooLarge.into());
        }
        // O conteúdo é opaco. Só se exige que quem assina diga ser quem está falando.
        if claimed_signer(&envelope) != Some(*me) {
            return Err(Refusal::Malformed.into());
        }
        let hash = sha256(&envelope);

        if !self.sessions.contains_key(&id) {
            self.member(me)?.openings.take(now.mono)?;
            if sequence != 1 || !self.sees(me, &to, now) {
                return Err(Refusal::NotAvailable.into());
            }
            let mine = |session: &&Session| session.sides[0].id == *me;
            if self.sessions.values().filter(mine).count() >= MAX_SESSIONS {
                return Err(Refusal::TooMany.into());
            }
        }
        // Uma sessão nova só entra na lista se a mensagem couber na caixa do outro.
        let mut opened = None;
        let session = match self.sessions.get_mut(&id) {
            Some(session) => session,
            None => opened.insert(Session {
                sides: [Side::new(*me), Side::new(to)],
                stage: Stage::Invited {
                    until: now.mono + ANSWER_LIFETIME,
                },
            }),
        };
        let (side, other) = session.sides_of(me).ok_or(Refusal::NotAvailable)?;
        if other != to {
            return Err(Refusal::NotAvailable.into());
        }
        if side.sequence == sequence && side.last == hash {
            return Ok(());
        }
        if side.sequence + 1 != sequence || sequence > MAX_SEQUENCE {
            return Err(Refusal::OutOfOrder.into());
        }
        let member = self.members.get_mut(&to).ok_or(Refusal::NotAvailable)?;
        if member.inbox.len() >= MAX_INBOX {
            return Err(Problem {
                error: Refusal::TooMany,
                retry_after_ms: Some(1000),
            });
        }
        member.cursor += 1;
        member.inbox.push_back(Letter {
            until: now.mono + MESSAGE_LIFETIME,
            message: Incoming {
                cursor: member.cursor,
                session: id,
                from: *me,
                envelope: Blob(envelope),
            },
        });
        (side.sequence, side.last) = (sequence, hash);
        let answering = session.sides[1].id == *me;
        if answering && matches!(session.stage, Stage::Invited { .. }) {
            session.stage = Stage::Answered {
                until: now.mono + START_LIFETIME,
            };
        }
        if let Some(session) = opened {
            self.sessions.insert(id, session);
        }
        Ok(())
    }

    /// Começa uma busca de mensagens. A anterior, se houver, termina vazia.
    pub fn begin_poll(&mut self, me: &PeerId) -> Result<u64, Problem> {
        let member = self.member(me)?;
        member.poll += 1;
        Ok(member.poll)
    }

    /// O que chegou depois de `after`, ou `None` se ainda não há nada. Informar um cursor confirma o
    /// recebimento de tudo até ele. Sem confirmação, a mesma mensagem é entregue de novo.
    pub fn fetch(
        &mut self,
        me: &PeerId,
        poll: u64,
        after: u64,
        now: Moment,
    ) -> Result<Option<Vec<Incoming>>, Problem> {
        self.expire(now);
        let member = self.member(me)?;
        if member.poll != poll {
            return Ok(Some(Vec::new()));
        }
        if after > member.cursor {
            return Err(Refusal::OutOfOrder.into());
        }
        member.inbox.retain(|letter| letter.message.cursor > after);
        let messages: Vec<_> = member
            .inbox
            .iter()
            .take(MAX_BATCH)
            .map(|letter| letter.message.clone())
            .collect();
        Ok((!messages.is_empty()).then_some(messages))
    }

    // Sessão --------------------------------------------------------------------------------------

    /// Sessão de que `me` participa e em que os dois já falaram.
    fn answered(&mut self, me: &PeerId, id: &SessionId) -> Result<&mut Session, Problem> {
        Ok(self
            .sessions
            .get_mut(id)
            .filter(|s| s.has(me) && !matches!(s.stage, Stage::Invited { .. }))
            .ok_or(Refusal::NotAvailable)?)
    }

    /// Renova a validade para `me`.
    pub fn renew(&mut self, me: &PeerId, id: &SessionId, now: Moment) -> Result<Lease, Problem> {
        self.expire(now);
        let session = self.answered(me, id)?;
        let until = now.mono + LEASE;
        let ends = match session.stage {
            Stage::Running { ends } => ends,
            _ => {
                // O outro lado também tem de começar a renovar.
                session.sides.iter_mut().for_each(|side| side.lease = until);
                now.mono + SESSION_LIMIT
            }
        };
        session.stage = Stage::Running { ends };
        let until = ends.min(until);
        let (side, _) = session.sides_of(me).ok_or(Refusal::NotAvailable)?;
        side.lease = until;
        Ok(Lease {
            valid_for_ms: millis(until - now.mono),
            session_ends_in_ms: millis(ends - now.mono),
        })
    }

    /// Encerra a sessão para os dois. Mensagens já entregues à caixa continuam lá, para que uma
    /// desistência assinada ainda chegue.
    pub fn end(&mut self, me: &PeerId, id: &SessionId, now: Moment) -> Result<(), Problem> {
        self.expire(now);
        if !self.sessions.get(id).is_some_and(|s| s.has(me)) {
            return Err(Refusal::NotAvailable.into());
        }
        self.end_sessions(|other, _| other == id);
        Ok(())
    }

    // Relay ---------------------------------------------------------------------------------------

    /// Credencial de relay de `me` nesta sessão. Uma por participante: repetir devolve a mesma.
    pub fn relay(
        &mut self,
        me: &PeerId,
        id: &SessionId,
        now: Moment,
    ) -> Result<RelayStep, Problem> {
        self.expire(now);
        let (rules, enabled) = (self.rules, self.admission.relay);
        let month = month_of(now.unix);
        let issued = if self.usage.month == month {
            self.usage.issued
        } else {
            0
        };
        let day = now.unix / 86_400;
        let today = match self.daily.get(me) {
            Some((d, count)) if *d == day => *count,
            _ => 0,
        };
        let (side, _) = self
            .answered(me, id)?
            .sides_of(me)
            .ok_or(Refusal::NotAvailable)?;
        let answer = |status| Ok(RelayStep::Answer(status, None));
        match &side.relay {
            Slot::Ready { until, credential } if now.mono < *until => {
                let relay = Relay {
                    urls: credential.urls.clone(),
                    username: credential.username.clone(),
                    credential: credential.password.clone(),
                    valid_for_ms: millis(*until - now.mono),
                    max_bits_per_second: RELAY_MAX_BITS_PER_SECOND,
                    max_packets_per_second: RELAY_MAX_PACKETS_PER_SECOND,
                };
                return Ok(RelayStep::Answer(RelayStatus::Ready, Some(relay)));
            }
            Slot::Issuing => return Ok(RelayStep::Wait),
            Slot::Failed { until } if now.mono < *until => {
                return answer(RelayStatus::Unavailable);
            }
            _ => {}
        }
        if !rules.configured {
            return answer(RelayStatus::NotConfigured);
        }
        if !enabled {
            return answer(RelayStatus::Disabled);
        }
        if issued >= rules.per_month || today >= rules.per_day {
            return answer(RelayStatus::OverQuota);
        }
        side.relay = Slot::Issuing;
        self.daily.insert(*me, (day, today + 1));
        self.usage = Usage {
            month,
            issued: issued + 1,
        };
        Ok(RelayStep::Issue(self.usage))
    }

    /// Guarda o resultado de uma emissão. Se a sessão acabou enquanto isso, a credencial vai para a
    /// lista de revogação.
    pub fn relay_issued(
        &mut self,
        me: &PeerId,
        id: &SessionId,
        result: Option<Credential>,
        now: Moment,
    ) {
        self.expire(now);
        let side = self.sessions.get_mut(id).and_then(|s| s.sides_of(me));
        match (side, result) {
            (Some((side, _)), Some(credential)) => {
                side.relay = Slot::Ready {
                    until: now.mono + RELAY_LIFETIME,
                    credential,
                };
            }
            (Some((side, _)), None) => {
                side.relay = Slot::Failed {
                    until: now.mono + RELAY_RETRY,
                };
            }
            (None, Some(credential)) => self.revocations.push(credential.username),
            (None, None) => {}
        }
    }

    /// Uso do relay neste mês e o teto.
    pub fn relay_usage(&self, now: Moment) -> (u32, u32) {
        let current = self.usage.month == month_of(now.unix);
        let issued = if current { self.usage.issued } else { 0 };
        (issued, self.rules.per_month)
    }
}

/// Ano e mês, em UTC, como `202612`.
fn month_of(unix: u64) -> u32 {
    // Dias contados em anos que começam em março, para o dia extra ficar no fim.
    let days = unix / 86_400 + 719_468;
    let era = days / 146_097;
    let of_era = days % 146_097;
    let year = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let shifted = (5 * of_year + 2) / 153;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year + era * 400 + u64::from(month <= 2);
    u32::try_from(year * 100 + month).unwrap_or(u32::MAX)
}
