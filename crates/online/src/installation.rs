use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::{Debug, Formatter};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant as StdInstant};

use kkvm_identity::{Identity, PeerId};
use kkvm_signal_api::{
    self as api, Access, Done, InSession, Inbox, LEASE, MAX_WAIT, Peers, Presence, Problem,
    RENEW_EVERY, Refusal, SESSION_LIMIT, Servers, Visibility, millis, route,
};
use kkvm_signaling_protocol::SessionId;
use serde::de::DeserializeOwned;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep_until};

use crate::error::OnlineError;
use crate::lock;
use crate::outbox::{Message, Outbox};
use crate::server::{Ask, Line, PATIENCE, Seat};
use crate::work::{Slot, persist};

/// Por quanto tempo insistir, sem avisar, no que ninguém está olhando.
const PERSISTENCE: Duration = Duration::from_secs(20);
/// Menor intervalo entre duas buscas que não trouxeram nada.
const CALM: Duration = Duration::from_millis(250);
/// Quanto o servidor pode esperar pelo provedor de relay, com folga.
const RELAY_WAIT: Duration = Duration::from_secs(10);

/// Um par aceito por esta instalação, que o servidor diz estar disponível ou que escreveu.
///
/// Só este crate cria um, sempre depois de comparar com a lista anunciada. **Não é uma aprovação**: quem
/// decide é a pessoa do outro lado, em um envelope assinado.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct KnownPeer(PeerId);

impl KnownPeer {
    /// Chave do par.
    pub fn id(&self) -> PeerId {
        self.0
    }
}

impl Debug for KnownPeer {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "KnownPeer({:02x}{:02x}…)", self.0[0], self.0[1])
    }
}

/// Envelope recebido, ainda não conferido.
#[derive(Clone, PartialEq, Eq)]
pub struct Incoming {
    /// Quem enviou, segundo o servidor. A prova é a assinatura do envelope.
    pub from: KnownPeer,
    /// Sessão a que pertence.
    pub session: SessionId,
    /// O envelope, para `kkvm-signaling-protocol`.
    pub envelope: Vec<u8>,
}

impl Debug for Incoming {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Incoming")
            .field("from", &self.from)
            .field("session", &self.session)
            .field("bytes", &self.envelope.len())
            .finish()
    }
}

/// Validade de uma sessão. É contada de antes do pedido, então a demora da rede nunca a aumenta.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lease {
    /// Vale até aqui, se não for renovada.
    pub until: StdInstant,
    /// Limite que nenhuma renovação ultrapassa.
    pub hard_limit: StdInstant,
}

impl Lease {
    /// A mesma validade para a máquina de sessão, que conta o tempo desde `origin`.
    pub fn since(&self, origin: StdInstant) -> kkvm_session::Lease {
        kkvm_session::Lease {
            until: self.until.saturating_duration_since(origin),
            hard_limit: self.hard_limit.saturating_duration_since(origin),
        }
    }
}

/// Esta instalação, autenticada no sinalizador.
///
/// O acesso é renovado sozinho enquanto alguma operação for chamada. Se nada for chamado por 15 minutos,
/// se o servidor reiniciar ou se outro programa entrar com a mesma identidade, as operações devolvem
/// [`OnlineError::AccessEnded`]. Nada volta sozinho depois disso: é preciso soltar esta instalação,
/// autenticar de novo e anunciar outra vez.
///
/// Soltar cancela os pedidos em andamento. Para sair do servidor na mesma hora, e não quando os prazos
/// vencerem, anuncie antes uma lista vazia: `announce(&[], false)`.
pub struct Installation {
    core: Arc<Core>,
    announcing: Slot<Result<Option<StdInstant>, OnlineError>, (Vec<PeerId>, bool)>,
    looking: Slot<Result<Vec<PeerId>, OnlineError>>,
    fetching: Slot<Result<(), OnlineError>>,
    sessions: Mutex<HashMap<SessionId, Arc<Session>>>,
    // Por último: o lugar só fica livre depois de cancelado o que está acima.
    _seat: Seat,
}

/// O que está em curso em uma sessão. Fica fora de [`Core`] para que soltar a [`Installation`] cancele
/// tudo: as tarefas seguram o `Core`, e ele não as segura.
#[derive(Default)]
struct Session {
    sending: Slot<Result<(), OnlineError>, Message>,
    renewing: Slot<Result<Lease, OnlineError>>,
    relaying: Slot<Result<Servers, OnlineError>>,
    outbox: Arc<tokio::sync::Mutex<Outbox>>,
    lease: Arc<Mutex<Option<Granted>>>,
}

/// Última validade concedida e quando foi pedida.
#[derive(Clone, Copy)]
struct Granted {
    at: Instant,
    until: Instant,
    hard_limit: Instant,
}

impl Debug for Installation {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Installation").finish_non_exhaustive()
    }
}

impl Installation {
    pub(crate) fn new(seat: Seat, me: Arc<Identity>, access: Access) -> Self {
        let core = Core {
            line: seat.line(),
            me,
            instance: access.instance,
            pass: tokio::sync::Mutex::new(Pass::from(access)),
            accepts: Mutex::default(),
            letters: Mutex::default(),
        };
        Self {
            core: Arc::new(core),
            announcing: Slot::default(),
            looking: Slot::default(),
            fetching: Slot::default(),
            sessions: Mutex::default(),
            _seat: seat,
        }
    }

    /// Diz quem esta instalação aceita e abre ou fecha a visibilidade dela. Substitui o anúncio anterior,
    /// e tirar alguém da lista encerra a sessão com ele.
    ///
    /// Devolve até quando ela fica visível. A visibilidade não se renova sozinha: mantê-la aberta depende
    /// de outro anúncio, e isso é decisão da pessoa.
    pub async fn announce(
        &self,
        accepts: &[PeerId],
        visible: bool,
    ) -> Result<Option<StdInstant>, OnlineError> {
        // Aqui vale desde já, mesmo que o servidor demore a saber.
        *lock(&self.core.accepts) = accepts.iter().copied().collect();
        let question = (accepts.to_vec(), visible);
        let presence = Presence {
            accepts: accepts.to_vec(),
            visible,
        };
        let core = self.core.clone();
        let announce = || async move {
            let ask = Ask::put(route::PRESENCE, &presence);
            let sent = Instant::now();
            let answer = core.insist::<Visibility>(PATIENCE, ask).await?;
            let lasts = Duration::from_millis(answer.visible_for_ms);
            Ok(visible.then(|| (sent + lasts.min(api::VISIBILITY)).into_std()))
        };
        self.announcing.run(question, announce).await
    }

    /// Pares aceitos que estão visíveis agora.
    pub async fn peers(&self) -> Result<Vec<KnownPeer>, OnlineError> {
        let core = self.core.clone();
        let look = || async move {
            let answer = core.insist::<Peers>(PATIENCE, Ask::get(route::PEERS));
            Ok(answer.await?.peers)
        };
        let peers = self.looking.run((), look).await?;
        let known = |id: PeerId| self.core.known(id);
        Ok(peers.into_iter().filter_map(known).collect())
    }

    /// Entrega um envelope. O primeiro de uma sessão a abre, e só alcança um par visível.
    ///
    /// Se falhar por algo passageiro, ou for cancelada, chame de novo com o mesmo envelope: ele não chega
    /// duas vezes. Um envelope diferente só sai depois do anterior.
    pub async fn send(
        &self,
        to: KnownPeer,
        session: SessionId,
        envelope: Vec<u8>,
    ) -> Result<(), OnlineError> {
        let here = self.session(session);
        let (core, outbox) = (self.core.clone(), here.outbox.clone());
        let message = (to.0, envelope);
        let question = message.clone();
        let send = || async move {
            // A caixa é solta a cada tentativa, para que `end` não espere pelas pausas entre elas.
            let attempt = || async { outbox.lock().await.deliver(&core, session, &message).await };
            persist(Instant::now() + PERSISTENCE, attempt).await
        };
        here.sending.run(question, send).await
    }

    /// Espera o próximo envelope, em ordem. Pode esperar para sempre.
    ///
    /// Cancelar não perde mensagem: ela só é dada por recebida depois de sair daqui. Uma falha passageira
    /// é tentada de novo por 20 s antes de ser devolvida, e chamar outra vez continua do mesmo ponto.
    pub async fn next(&self) -> Result<Incoming, OnlineError> {
        loop {
            let first = lock(&self.core.letters).ready.pop_front();
            match first {
                // Quem deixou de ser aceito depois de escrever também não é ouvido.
                Some(message) if self.core.known(message.from.0).is_some() => return Ok(message),
                Some(_) => {}
                None => {
                    let core = self.core.clone();
                    let fetch = || async move { core.fetch().await };
                    self.fetching.run((), fetch).await?;
                }
            }
        }
    }

    /// Renova a validade da sessão e devolve a nova.
    ///
    /// Na primeira vez, renova já. Depois, espera até completar [`RENEW_EVERY`] desde a anterior: basta
    /// chamar de novo a cada resposta. Só renova enquanto alguém chama, então quem para de chamar deixa a
    /// sessão acabar. Uma falha passageira é tentada de novo até a validade atual vencer.
    pub async fn renew(&self, session: SessionId) -> Result<Lease, OnlineError> {
        let here = self.session(session);
        let (core, lease) = (self.core.clone(), here.lease.clone());
        let renew = || async move { core.renew(session, &lease).await };
        here.renewing.run((), renew).await
    }

    /// Pede os servidores de conexão desta sessão, depois que os dois lados já falaram nela.
    ///
    /// Ficar sem relay não é erro: a resposta diz o motivo, e a conexão direta continua possível.
    pub async fn relay(&self, session: SessionId) -> Result<Servers, OnlineError> {
        let here = self.session(session);
        let core = self.core.clone();
        let ask = Ask::post(route::RELAY, &InSession { session: session.0 }).patient(RELAY_WAIT);
        let relay = || async move { core.insist(PATIENCE, ask).await };
        here.relaying.run((), relay).await
    }

    /// Encerra a sessão para os dois lados e esquece o que havia dela aqui.
    ///
    /// Começa na hora, e segue mesmo que ninguém espere e que a [`Installation`] seja solta. O que ainda
    /// não tinha saído não sai mais. Para que o outro lado saiba da desistência sem esperar um prazo, envie
    /// antes o envelope que a declara.
    pub fn end(&self, session: SessionId) -> JoinHandle<()> {
        let here = lock(&self.sessions).remove(&session).unwrap_or_default();
        let core = self.core.clone();
        tokio::spawn(async move {
            // Um envio já feito chega antes, ou abriria de novo o que está sendo encerrado.
            here.outbox.lock().await.close();
            drop(here);
            let ask = Ask::post(route::END, &InSession { session: session.0 });
            // Se não der certo, a sessão acaba sozinha: ninguém mais a renova.
            let _ = core.insist::<Done>(PERSISTENCE, ask).await;
        })
    }

    fn session(&self, id: SessionId) -> Arc<Session> {
        lock(&self.sessions).entry(id).or_default().clone()
    }
}

/// O que as tarefas em andamento compartilham.
pub struct Core {
    line: Arc<Line>,
    me: Arc<Identity>,
    /// Funcionamento do servidor em que esta instalação entrou.
    instance: [u8; 16],
    pass: tokio::sync::Mutex<Pass>,
    /// Quem esta instalação aceita, segundo o último anúncio.
    accepts: Mutex<HashSet<PeerId>>,
    letters: Mutex<Letters>,
}

#[derive(Default)]
struct Letters {
    /// Tudo até aqui foi recebido.
    cursor: u64,
    ready: VecDeque<Incoming>,
}

/// Acesso vigente.
struct Pass {
    token: String,
    renew_at: Instant,
    expires_at: Instant,
    /// Se o servidor ainda o reconhece, pelo que se sabe.
    sure: bool,
}

impl From<Access> for Pass {
    fn from(access: Access) -> Self {
        let (now, valid) = (Instant::now(), Duration::from_millis(access.valid_for_ms));
        Self {
            token: access.token,
            renew_at: now + valid.min(api::ACCESS_LIFETIME) * 4 / 5,
            expires_at: now + valid.min(api::ACCESS_LIFETIME),
            sure: true,
        }
    }
}

impl Core {
    fn known(&self, id: PeerId) -> Option<KnownPeer> {
        lock(&self.accepts).contains(&id).then_some(KnownPeer(id))
    }

    /// Acesso para o próximo pedido, trocado antes de vencer.
    async fn token(&self) -> Result<String, OnlineError> {
        let mut pass = self.pass.lock().await;
        let now = Instant::now();
        // Depois de vencido, o servidor já pode ter esquecido a presença. Entrar de novo em silêncio
        // esconderia isso.
        if now >= pass.expires_at {
            return Err(OnlineError::AccessEnded);
        }
        if !pass.sure || now >= pass.renew_at {
            // A resposta pode se perder depois de o servidor já ter trocado o acesso.
            pass.sure = false;
            let access = self
                .line
                .login(&self.me)
                .await
                .map_err(OnlineError::in_use)?;
            if access.instance != self.instance {
                return Err(OnlineError::AccessEnded);
            }
            *pass = Pass::from(access);
        }
        Ok(pass.token.clone())
    }

    /// Faz um pedido com o acesso vigente.
    pub async fn call<T: DeserializeOwned>(
        &self,
        ask: Ask,
    ) -> Result<Result<T, Problem>, OnlineError> {
        let mut token = self.token().await?;
        loop {
            let answer = self.line.ask(ask.clone(), Some(&token)).await;
            match answer.map_err(OnlineError::in_use)? {
                Err(problem) if problem.error == Refusal::Unauthenticated => {
                    // Outro pedido pode ter trocado o acesso enquanto este viajava.
                    let current = self.token().await?;
                    if current == token {
                        return Err(OnlineError::AccessEnded);
                    }
                    token = current;
                }
                answer => return Ok(answer),
            }
        }
    }

    /// O mesmo, repetindo enquanto a falha for passageira.
    async fn insist<T: DeserializeOwned>(
        &self,
        patience: Duration,
        ask: Ask,
    ) -> Result<T, OnlineError> {
        let ask = &ask;
        let attempt = || async move { Ok(self.call(ask.clone()).await??) };
        persist(Instant::now() + patience, attempt).await
    }

    /// Uma busca de mensagens, que espera se não houver nenhuma.
    async fn fetch(&self) -> Result<(), OnlineError> {
        let attempt = || async move {
            let after = lock(&self.letters).cursor;
            let wait = millis(MAX_WAIT);
            let path = format!("{}?after={after}&wait_ms={wait}", route::MESSAGES);
            let asked = Instant::now();
            let ask = Ask::get(path).patient(MAX_WAIT);
            if !self.keep(self.call(ask).await??) {
                // Um servidor que não espera não pode virar um laço apertado.
                sleep_until(asked + CALM).await;
            }
            Ok(())
        };
        persist(Instant::now() + PERSISTENCE, attempt).await
    }

    /// Guarda o que chegou e diz se há algo a entregar. O que vem de quem não é aceito aqui é descartado: o
    /// servidor não decide quem pode falar com esta instalação.
    fn keep(&self, inbox: Inbox) -> bool {
        let mut letters = lock(&self.letters);
        for message in inbox.messages {
            if message.cursor <= letters.cursor {
                continue;
            }
            letters.cursor = message.cursor;
            if let Some(from) = self.known(message.from) {
                letters.ready.push_back(Incoming {
                    from,
                    session: SessionId(message.session),
                    envelope: message.envelope.0,
                });
            }
        }
        !letters.ready.is_empty()
    }

    async fn renew(
        &self,
        session: SessionId,
        lease: &Mutex<Option<Granted>>,
    ) -> Result<Lease, OnlineError> {
        let last = *lock(lease);
        let limit = match last {
            Some(last) => {
                sleep_until(last.at + RENEW_EVERY).await;
                last.until
            }
            None => Instant::now() + LEASE,
        };
        let request = InSession { session: session.0 };
        let request = &request;
        let attempt = || async move {
            let at = Instant::now();
            let ask = Ask::post(route::LEASE, request);
            let answer = self.call::<api::Lease>(ask).await??;
            // O servidor não decide mais do que o contrato permite.
            let lasts = |ms, most: Duration| at + Duration::from_millis(ms).min(most);
            Ok(Granted {
                at,
                until: lasts(answer.valid_for_ms, LEASE),
                hard_limit: lasts(answer.session_ends_in_ms, SESSION_LIMIT),
            })
        };
        let mut granted = persist(limit, attempt).await?;
        if let Some(last) = last {
            granted.hard_limit = granted.hard_limit.min(last.hard_limit);
        }
        granted.until = granted.until.min(granted.hard_limit);
        *lock(lease) = Some(granted);
        Ok(Lease {
            until: granted.until.into_std(),
            hard_limit: granted.hard_limit.into_std(),
        })
    }
}
