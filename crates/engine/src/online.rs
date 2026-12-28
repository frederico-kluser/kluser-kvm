//! A entrada no servidor e a presença são ações distintas. Toda resposta tardia pertence a uma
//! tentativa de entrada ou a uma sessão específica. Sair invalida ambas.
use std::fmt;
use std::future::pending;
use std::sync::Arc;
use std::time::{Duration, Instant};

use kkvm_identity::PeerId;
use kkvm_online::{Incoming, Installation, KnownPeer, OnlineError, Server, ServerProfile};
use kkvm_session::Cause;
use tokio::time::timeout;
use zeroize::Zeroizing;

use crate::Failure;
use crate::run::{Core, Inside};
use crate::tasks::Task;

/// Resposta de uso único. Some da memória do comando ao deixar de ser necessária.
#[derive(Clone, PartialEq, Eq)]
pub struct EntryCode(Zeroizing<String>);

impl From<String> for EntryCode {
    fn from(text: String) -> Self {
        Self(Zeroizing::new(text))
    }
}

impl fmt::Debug for EntryCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("EntryCode(..)")
    }
}

/// Etapa da entrada. Ninguém fica visível só por entrar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessStage {
    /// Conferindo o servidor ou a chave desta instalação.
    Entering,
    /// O servidor pede o código do autenticador.
    Code,
    /// Esta instalação provou a identidade.
    Ready,
}

/// Informações públicas da conexão. A lista contém só chaves já conhecidas.
#[derive(Clone, PartialEq, Eq)]
pub struct OnlineView {
    /// Etapa atual.
    pub stage: AccessStage,
    /// Último instante de visibilidade, apenas quando a pessoa a abriu.
    pub visible_until: Option<Instant>,
    /// Pares que responderam à consulta.
    pub peers: Vec<PeerId>,
    /// Uma atualização já está a caminho.
    pub updating: bool,
}

impl fmt::Debug for OnlineView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OnlineView")
            .field("peers", &self.peers.len())
            .finish()
    }
}

#[derive(Default)]
pub(crate) struct Access {
    ticket: u64,
    job: Option<Task>,
    challenge: Option<Server>,
    pub account: Option<Arc<Installation>>,
    peers: Vec<KnownPeer>,
    visible: Option<Instant>,
    // Com a conexão aberta, só a tarefa da concessão fala com o servidor.
    pub connected: bool,
}

pub(crate) enum News {
    Challenge(Server, OnlineError),
    Entered(Arc<Installation>, Vec<KnownPeer>),
    Visibility(Option<Instant>),
    Found(Vec<KnownPeer>),
    Failed(OnlineError),
}

impl Access {
    pub fn started(&self) -> bool {
        self.account.is_some() || self.job.is_some() || self.challenge.is_some()
    }

    pub fn view(&self) -> Option<OnlineView> {
        let stage = if self.account.is_some() {
            AccessStage::Ready
        } else if self.challenge.is_some() {
            AccessStage::Code
        } else if self.job.is_some() {
            AccessStage::Entering
        } else {
            return None;
        };
        Some(OnlineView {
            stage,
            visible_until: self.visible,
            peers: self.peers.iter().map(KnownPeer::id).collect(),
            updating: self.job.is_some(),
        })
    }

    pub fn expire(&mut self, now: Instant) -> bool {
        if self.visible.is_some_and(|until| now >= until) {
            self.visible = None;
            return true;
        }
        false
    }

    pub fn visible(&self) -> bool {
        self.visible.is_some_and(|until| until > Instant::now())
    }

    pub fn find(&self, peer: PeerId) -> Option<KnownPeer> {
        self.peers.iter().find(|p| p.id() == peer).copied()
    }

    pub async fn next(&self) -> Result<Incoming, OnlineError> {
        match &self.account {
            Some(account) if !self.connected => account.next().await,
            _ => pending().await,
        }
    }

    /// Invalida inclusive uma resposta já na fila do motor.
    pub fn take(&mut self) -> Option<Arc<Installation>> {
        let account = self.account.take();
        *self = Self {
            ticket: self.ticket.wrapping_add(1),
            ..Self::default()
        };
        account
    }
}

impl Core {
    fn query(&mut self, work: impl Future<Output = Result<News, OnlineError>> + 'static) {
        let inside = self.inside.clone();
        self.online.ticket = self.online.ticket.wrapping_add(1);
        let ticket = self.online.ticket;
        self.online.job = Some(Task::spawn(async move {
            let _ = inside.send(Inside::Online(
                ticket,
                work.await.unwrap_or_else(News::Failed),
            ));
        }));
    }

    pub fn go_online(&mut self, profile: ServerProfile) {
        if self.session.is_some() || self.is_meeting() || self.online.started() {
            return;
        }
        let server = match Server::new(profile) {
            Ok(server) => server,
            Err(error) => return self.problem(error.into()),
        };
        self.reception = None;
        self.search = None;
        self.typed = None;
        self.enter(server, None);
    }

    pub fn submit_code(&mut self, code: EntryCode) {
        if self.session.is_none()
            && let Some(server) = self.online.challenge.take()
        {
            self.enter(server, Some(code));
        }
    }

    fn enter(&mut self, server: Server, code: Option<EntryCode>) {
        self.notice = None;
        let me = Arc::clone(&self.me);
        let peers: Vec<_> = self.peers.iter().map(|p| p.id).collect();
        self.query(async move {
            let result = match code {
                Some(code) => server.enter(&code.0).await,
                None => server.knock().await,
            };
            let edge = match result {
                Err(
                    e @ (OnlineError::CodeNeeded
                    | OnlineError::CodeMalformed
                    | OnlineError::CodeRejected(_)
                    | OnlineError::CodeReused),
                ) => {
                    return Ok(News::Challenge(server, e));
                }
                other => other?,
            };
            let account = Arc::new(edge.authenticate(me).await?);
            account.announce(&peers, false).await?;
            let found = account.peers().await?;
            Ok(News::Entered(account, found))
        });
    }

    pub fn update_online(&mut self, visible: Option<bool>) {
        let Some(account) = self.online.account.clone() else {
            return;
        };
        if self.session.is_some() {
            return;
        }
        if self.online.job.is_some() {
            // Esconder vence inclusive um pedido de abertura em andamento.
            if visible == Some(false) {
                self.go_offline();
            }
            return;
        }
        self.notice = None;
        if visible == Some(false) {
            self.online.visible = None;
        }
        let peers: Vec<_> = self.peers.iter().map(|p| p.id).collect();
        self.query(async move {
            match visible {
                Some(show) => Ok(News::Visibility(account.announce(&peers, show).await?)),
                None => Ok(News::Found(account.peers().await?)),
            }
        });
    }

    pub fn online_result(&mut self, ticket: u64, result: News) {
        if ticket != self.online.ticket {
            return;
        }
        self.online.job = None;
        match result {
            News::Challenge(server, error) => {
                self.online.challenge = Some(server);
                if error != OnlineError::CodeNeeded {
                    self.problem(error.into());
                }
            }
            News::Entered(account, peers) => {
                self.online.account = Some(account);
                self.online.peers = peers;
            }
            News::Visibility(until) => self.online.visible = until,
            News::Found(peers) => self.online.peers = peers,
            News::Failed(error) => {
                self.go_offline();
                self.problem(error.into());
            }
        }
    }

    /// Retira a presença ao aceitar ou abrir uma sessão. Continua aceitando os envelopes dela.
    pub fn hide_online(&mut self) {
        self.online.visible = None;
        let Some(account) = self.online.account.clone() else {
            return;
        };
        let peers: Vec<_> = self.peers.iter().map(|p| p.id).collect();
        self.query(async move { Ok(News::Visibility(account.announce(&peers, false).await?)) });
    }

    pub fn go_offline(&mut self) {
        if !self.online.started() {
            return;
        }
        if self.session.is_some() {
            // A sessão manda a despedida assinada antes de sair.
            self.stop_here();
        } else if let Some(account) = self.online.take() {
            self.farewells.spawn_local(async move {
                let _ = timeout(Duration::from_secs(3), account.announce(&[], false)).await;
            });
        }
        self.dirty = true;
    }

    pub fn online_letter(&mut self, letter: Result<Incoming, OnlineError>) {
        self.dirty = true;
        match letter {
            Ok(letter) => self.envelope(letter),
            Err(error) if self.session.is_some() => {
                self.stop(Cause::LinkLost, Some(Failure::Online(error)));
            }
            Err(error) => {
                self.go_offline();
                self.problem(error.into());
            }
        }
    }
}
