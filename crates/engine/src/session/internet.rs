//! Convite, aceite e descrições assinadas pelo mesmo protocolo da rede local. O servidor
//! encaminha os envelopes e limita o tempo. Ele não decide se o par pode controlar.
use std::sync::Arc;
use std::time::{Duration, Instant};

use kkvm_identity::{Identity, PeerId};
use kkvm_net::{Interface, Reach, RelayAccess, Servers, Wire};
use kkvm_online::{Incoming, Installation, KnownPeer, Lease, OnlineError};
use kkvm_session::{Cause, Epoch, Event as Step, Grants, Role, State};
use kkvm_signaling_protocol::{
    Agreement, AwaitingOffer, Invited, Inviting, RefusalReason, Reply, Route, Sdp, SessionId,
    cancel, is_cancel,
};
use tokio::sync::mpsc::{Receiver, Sender, UnboundedSender, channel};
use tokio::time::timeout;

use super::{Path, Talk};
use crate::Failure;
use crate::run::{Core, Inside};
use crate::tasks::{Clock, Task};

// Reservar tempo para uma volta do motor (100 ms) e o envio da ordem de parada ao agente.
// A expiração local sempre antecede a validade concedida pelo sinalizador.
const STOP_MARGIN: Duration = Duration::from_millis(300);

fn local_lease(lease: Lease, clock: Clock) -> kkvm_session::Lease {
    let lease = lease.since(clock.at(Duration::ZERO));
    kkvm_session::Lease {
        until: lease.until.saturating_sub(STOP_MARGIN),
        hard_limit: lease.hard_limit.saturating_sub(STOP_MARGIN),
    }
}

/// A caixa só carrega a resposta ao convite e a descrição de conexão.
pub(super) struct Contact {
    id: SessionId,
    peer: KnownPeer,
    pub reach: Reach,
    inbox: Sender<Vec<u8>>,
    renewals: Option<Task>,
    last: Option<Vec<u8>>,
}

impl Contact {
    pub fn goodbye(&mut self, talk: Talk, me: &Identity, role: Role, cause: Cause) {
        self.last = match talk {
            Talk::OnlineDecision(invited, _) => {
                let reason = match cause {
                    Cause::Expired => RefusalReason::TimedOut,
                    Cause::DeviceLost | Cause::ProcessLost => RefusalReason::Unable,
                    _ => RefusalReason::Declined,
                };
                Some(invited.refuse(me, reason))
            }
            _ if role == Role::Controller && !matches!(cause, Cause::PeerStop | Cause::Refused) => {
                Some(cancel(me, self.peer.id(), self.id))
            }
            _ => None,
        };
    }

    pub async fn close(self, account: Arc<Installation>) {
        drop(self.renewals);
        if let Some(bytes) = self.last {
            let _ = timeout(
                Duration::from_secs(2),
                account.send(self.peer, self.id, bytes),
            )
            .await;
        }
        let ending = account.end(self.id);
        let _ = timeout(Duration::from_secs(3), account.announce(&[], false)).await;
        let _ = timeout(Duration::from_secs(2), ending).await;
    }
}

/// Uma única negociação por vez. Soltar a tarefa abandona as esperas e a reserva no relay.
pub(super) struct Dialog {
    epoch: Epoch,
    me: Arc<Identity>,
    account: Arc<Installation>,
    peer: KnownPeer,
    id: SessionId,
    reach: Reach,
    clock: Clock,
    inside: UnboundedSender<Inside>,
    letters: Receiver<Vec<u8>>,
    cards: Arc<dyn Fn() -> Vec<Interface> + Send + Sync>,
}

impl Dialog {
    async fn receive(&mut self) -> Result<Vec<u8>, Failure> {
        self.letters
            .recv()
            .await
            .ok_or_else(|| OnlineError::NotAvailable.into())
    }

    async fn send(&self, bytes: Vec<u8>) -> Result<(), Failure> {
        self.account.send(self.peer, self.id, bytes).await?;
        Ok(())
    }

    /// Só depois que a aprovação assinada saiu ou foi conferida. A primeira concessão
    /// precisa chegar antes da proposta. As seguintes independem da negociação.
    async fn prepare(&self, grants: Grants) -> Result<(Servers, Vec<Interface>), Failure> {
        let lease = self.account.renew(self.id).await?;
        let _ = self.inside.send(Inside::Leased(self.epoch, grants, lease));
        let since = Instant::now();
        let answer = self.account.relay(self.id).await?;
        if self.reach == Reach::RelayOnly && answer.relay.is_none() {
            return Err(Failure::Other(answer.relay_status.to_string()));
        }
        let relay = answer.relay.map(|access| RelayAccess {
            urls: access.urls,
            username: access.username,
            credential: access.credential,
            valid_for: Duration::from_millis(access.valid_for_ms).saturating_sub(since.elapsed()),
            max_bits_per_second: access.max_bits_per_second.min(20_000_000),
            max_packets_per_second: access.max_packets_per_second.min(4_000),
            authorities: Vec::new(),
        });
        let cards = Arc::clone(&self.cards);
        let cards = tokio::task::spawn_blocking(move || cards())
            .await
            .map_err(|_| Failure::NoNetwork)?;
        Ok((
            Servers {
                stun: answer.stun,
                relay,
            },
            cards,
        ))
    }

    pub fn call(mut self, asking: Inviting, bytes: Vec<u8>) -> Talk {
        let task = Task::spawn(async move {
            let result = self.propose(asking, bytes).await;
            self.complete(result);
        });
        Talk::Calling { _task: task }
    }

    async fn propose(
        &mut self,
        asking: Inviting,
        bytes: Vec<u8>,
    ) -> Result<(Agreement, Wire), Failure> {
        self.send(bytes).await?;
        let answer = self.receive().await?;
        let granted = match asking.reply(&self.me, &answer, self.clock.now())? {
            Reply::Granted(grant) => grant,
            Reply::Refused(reason) => return Err(Failure::Refused(reason)),
        };
        let (servers, cards) = self.prepare(granted.grants()).await?;
        let (proposal, description) =
            Wire::offer_online(&cards, &servers, self.reach, granted.grants().video).await?;
        let (offering, signed) = granted.offer(&self.me, self.epoch.get(), Sdp(description))?;
        self.send(signed).await?;
        let answer = self.receive().await?;
        let agreement = offering.answer(&self.me, &answer, self.clock.now())?;
        let wire = proposal.accept(&agreement.remote.0)?;
        Ok((agreement, wire))
    }

    pub fn answer(mut self, waiting: AwaitingOffer, bytes: Vec<u8>, grants: Grants) -> Talk {
        let task = Task::spawn(async move {
            let result = self.respond(waiting, bytes, grants).await;
            self.complete(result);
        });
        Talk::Calling { _task: task }
    }

    async fn respond(
        &mut self,
        waiting: AwaitingOffer,
        bytes: Vec<u8>,
        grants: Grants,
    ) -> Result<(Agreement, Wire), Failure> {
        self.send(bytes).await?;
        let (servers, cards) = self.prepare(grants).await?;
        let bytes = self.receive().await?;
        let offer = waiting.offer(&self.me, &bytes, self.clock.now())?;
        let (wire, description) = Wire::answer_online(
            &cards,
            &servers,
            self.reach,
            grants.video,
            &offer.agreement().remote.0,
        )
        .await?;
        let (agreement, signed) = offer.answer(&self.me, Sdp(description))?;
        self.send(signed).await?;
        Ok((agreement, wire))
    }

    fn complete(self, result: Result<(Agreement, Wire), Failure>) {
        let _ = self
            .inside
            .send(Inside::Agreed(self.epoch, Box::new(result)));
    }
}

impl Core {
    fn dialog(
        &self,
        epoch: Epoch,
        account: Arc<Installation>,
        peer: KnownPeer,
        id: SessionId,
        reach: Reach,
    ) -> (Path, Dialog) {
        let (inbox, letters) = channel(2);
        let contact = Contact {
            id,
            peer,
            reach,
            inbox,
            renewals: None,
            last: None,
        };
        let dialog = Dialog {
            epoch,
            me: Arc::clone(&self.me),
            account,
            peer,
            id,
            reach,
            clock: self.clock,
            inside: self.inside.clone(),
            letters,
            cards: self.cards.clone(),
        };
        (Path::Internet(contact), dialog)
    }

    pub(crate) fn connect_online(&mut self, peer: PeerId, reach: Reach, video: bool) {
        if self.session.is_some() || self.is_meeting() || self.peers.get(&peer).is_none() {
            return;
        }
        let Some(account) = self.online.account.clone() else {
            return;
        };
        let Some(to) = self.online.find(peer) else {
            return self.problem(OnlineError::NotAvailable.into());
        };
        let wants = Grants {
            input: true,
            video: video && !self.decodes.is_empty(),
        };
        let route = match reach {
            Reach::Any => Route::Online,
            Reach::RelayOnly => Route::RelayOnly,
        };
        let (asking, bytes) = match Inviting::new(&self.me, peer, wants, route, self.clock.now()) {
            Ok(invite) => invite,
            Err(error) => return self.problem(error.into()),
        };
        let Some(epoch) = self.begin(Role::Controller, peer) else {
            return;
        };
        self.notice = None;
        self.outcome = None;
        self.hide_online();
        let id = asking.session();
        let (path, dialog) = self.dialog(epoch, account, to, id, reach);
        let talk = dialog.call(asking, bytes);
        let mut session = self.new_session(epoch, Role::Controller, peer, wants, path, talk);
        session.id = Some(id);
        self.session = Some(session);
    }

    pub(crate) fn envelope(&mut self, letter: Incoming) {
        let Some(account) = self.online.account.clone() else {
            return;
        };
        let Incoming {
            from,
            session: id,
            envelope: bytes,
        } = letter;
        let peer = from.id();
        if let Some(session) = &self.session {
            let Some(contact) = session.contact() else {
                return;
            };
            if contact.id == id && contact.peer == from && !session.open {
                if is_cancel(&self.me, &peer, id, &bytes) {
                    return self.stop(Cause::PeerStop, None);
                }
                if matches!(session.talk, Talk::Calling { .. }) {
                    let _ = contact.inbox.try_send(bytes);
                }
            }
            return;
        }
        if !self.online.visible() || self.is_meeting() {
            return;
        }
        let trusted = |key: &PeerId| *key == peer && self.peers.get(key).is_some();
        let Ok(invited) =
            Invited::open(&self.me, &bytes, trusted, &mut self.seen, self.clock.now())
        else {
            return;
        };
        // A modalidade só de imagem é exclusiva da rede local.
        if invited.peer() != peer || invited.session() != id || !invited.wants().input {
            return;
        }
        let reach = match invited.route() {
            Route::LanOnly => return,
            Route::Online => Reach::Any,
            Route::RelayOnly => Reach::RelayOnly,
        };
        let Some(epoch) = self.begin(Role::Receiver, peer) else {
            return;
        };
        self.hide_online();
        self.notice = None;
        self.outcome = None;
        let (path, dialog) = self.dialog(epoch, account, from, id, reach);
        let wants = invited.wants();
        let talk = Talk::OnlineDecision(invited, Box::new(dialog));
        let mut session = self.new_session(epoch, Role::Receiver, peer, wants, path, talk);
        session.id = Some(id);
        self.session = Some(session);
    }

    pub(crate) fn leased(&mut self, epoch: Epoch, grants: Grants, lease: Lease) {
        let Some(account) = self.online.account.clone() else {
            return;
        };
        if self.machine.state() != State::Validating || self.session_of(epoch).is_none() {
            return;
        }
        let lease = local_lease(lease, self.clock);
        if lease.until.min(lease.hard_limit) <= self.clock.mono() {
            return self.stop(Cause::LeaseExpired, None);
        }
        if !self.authorize(epoch, grants, Some(lease)) {
            return;
        }
        let inside = self.inside.clone();
        if let Some(session) = self.session_of(epoch)
            && let Path::Internet(contact) = &mut session.path
        {
            let id = contact.id;
            contact.renewals = Some(Task::spawn(async move {
                loop {
                    // O cliente desconta o tempo da rede e espera os 15 s entre pedidos.
                    let result = account.renew(id).await;
                    if inside.send(Inside::Renewed(epoch, result)).is_err() || result.is_err() {
                        break;
                    }
                }
            }));
        }
    }

    pub(crate) fn renewed(&mut self, epoch: Epoch, lease: Result<Lease, OnlineError>) {
        if self.session_of(epoch).and_then(|s| s.contact()).is_none() {
            return;
        }
        match lease {
            Ok(lease) => {
                let next = local_lease(lease, self.clock);
                self.drive(&[Step::LeaseRenewed {
                    epoch,
                    until: next.until.min(next.hard_limit),
                }]);
            }
            // Se nem a próxima tentativa couber no prazo, a concessão que já temos
            // continua valendo até seu limite local. Uma revogação vale imediatamente.
            Err(error) if error.is_temporary() => {}
            Err(error) => self.stop(Cause::LeaseExpired, Some(error.into())),
        }
    }
}
