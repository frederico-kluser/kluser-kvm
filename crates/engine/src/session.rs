//! Uma sessão, do pedido ao fim, nos dois papéis.
//!
//! Quem decide se a entrada pode passar são a máquina de estados e o processo de entrada, cada um com a própria
//! guarda. Este módulo só leva os acontecimentos de um para o outro.

use std::future::pending;
use std::net::SocketAddr;
use std::pin::pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use kkvm_identity::{Identity, PeerId};
use kkvm_ipc::{Beat, Bytes, Ending, Event, Opening, Order, Rehearsal, Waiting};
use kkvm_lan_signaling::{Client, Expect, Reply, Request, Topic};
use kkvm_media::{Shared, Watched};
use kkvm_net::{Interface, Wire};
use kkvm_platform::{Availability, Function, Held, Limitation, Monitor, SessionKind};
use kkvm_session::{Cause, Effect, Epoch, Event as Step, Grants, Role, State};
use kkvm_signaling_protocol::{
    Agreement, AwaitingOffer, Granted, Invited, Inviting, RefusalReason, Reply as Answer, Route,
    SETUP_LIFETIME, Sdp, SessionId, cancel, is_cancel,
};
use kkvm_transport::{Down, LinkEvent};
use kkvm_wire::{Body, PointerMode, StopReason};
use tokio::time::timeout;

mod internet;

use crate::Failure;
use crate::image::Image;
use crate::lan::addresses_of;
use crate::process::Worker;
use crate::run::{Core, Inside};
use crate::tasks::{Clock, Task};
use crate::view::{Notice, Outcome, SessionView, Stage};
use internet::{Contact, Dialog};

/// Tempo para a conexão direta abrir depois do acordo.
const CONNECT: Duration = Duration::from_secs(12);
/// Tempo para a última mensagem sair antes de a conexão fechar.
const LAST_WORDS: Duration = Duration::from_millis(200);
/// Tempo para o transporte se despedir.
const CLOSING: Duration = Duration::from_millis(50);
/// Depois de encerrar, o processo ainda consome a soltura de teclas que a pessoa segura.
const TAIL: Duration = Duration::from_secs(12);
/// Silêncio que mostra um processo travado. O vigia dele mesmo age antes disto.
const SILENCE: Duration = Duration::from_millis(1_500);
/// Tempo para outro processo soltar o que ficou pressionado, até a pessoa ser avisada. Ele continua tentando.
const RELEASE: Duration = Duration::from_secs(1);
/// Depois de uma sessão recebida, um clique na fila ainda pode ter vindo de quem controlava.
const QUARANTINE: Duration = Duration::from_secs(1);

/// O prazo de quem pede começa antes do de quem decide, pelo tempo de abrir o contato. Uma desistência com menos
/// do que isto por correr é o prazo de lá que venceu.
const HEAD_START: Duration = Duration::from_secs(2);
/// Tempo para o aviso de que este computador está sendo controlado voltar à tela.
const UNSEEN: Duration = Duration::from_secs(3);

/// Etapa da conversa que abre a sessão.
enum Talk {
    /// Quem controla pergunta, em uma tarefa própria. Soltar desiste.
    Calling { _task: Task },
    /// Quem recebe ainda não decidiu.
    Deciding(Invited, Reply),
    /// A mesma decisão para um convite assinado pela internet.
    OnlineDecision(Invited, Box<Dialog>),
    /// Quem recebe autorizou e espera a proposta.
    Awaiting(AwaitingOffer),
    /// Nada mais a combinar.
    Settled,
}

enum Path {
    Lan(Interface),
    Internet(Contact),
}

/// Sessão em andamento.
pub(crate) struct Session {
    pub epoch: Epoch,
    pub role: Role,
    peer: PeerId,
    nickname: String,
    pub grants: Grants,
    /// Só existe em uma sessão LAN autorizada para este monitor em particular.
    pub direct_display: Option<[u8; 16]>,
    path: Path,
    talk: Talk,
    id: Option<SessionId>,
    address: Option<SocketAddr>,
    generation: u32,
    pub wire: Option<Wire>,
    agent: Option<Worker>,
    /// O pedido do agente vale só no processo dele. O motor também precisa
    /// encaminhar os pulsos sem atraso, mesmo com o painel em segundo plano.
    #[cfg(target_os = "macos")]
    _activity: Option<kkvm_platform_macos::InputActivity>,
    /// O processo de entrada abriu a sessão. Daqui em diante é ele quem a encerra.
    pub open: bool,
    /// O sistema já entregou o que o processo de entrada precisa.
    pub prepared: bool,
    /// O par pediu para começar.
    asked: bool,
    /// Quem recebe não tem mais nada a decidir na tela.
    pub admitted: bool,
    /// O processo já encerrou, ou morreu.
    ended: bool,
    /// Última vez que o processo falou.
    heard: Instant,
    /// Até quando a conexão precisa abrir.
    setup: Option<Instant>,
    /// O que está pressionado aqui por ordem do par, caso o processo morra.
    held: Vec<Held>,
    rehearsal: Option<Rehearsal>,
    waiting: Option<Waiting>,
    pub mode: PointerMode,
    limitations: Vec<Limitation>,
    pub monitors: (u16, Vec<Monitor>),
    pub image: Image,
    rtt: Option<Duration>,
    since: Option<Instant>,
    failure: Option<Failure>,
    ending: Option<Ending>,
}

/// O que chegou a uma sessão.
pub(crate) enum Incoming {
    /// Do processo de entrada, ou `None` se ele terminou.
    Agent(Option<Event>),
    /// Da conexão.
    Wire(LinkEvent),
    /// Da captura da tela deste computador.
    Shared(Shared),
    /// De quem decodifica a imagem do outro.
    Watched(Watched),
    /// Quem pediu desistiu antes da decisão.
    GivenUp,
}

/// Próximo acontecimento da sessão. Pode ser cancelada sem perder nada.
pub(crate) async fn next(session: &mut Option<Session>) -> Incoming {
    let Some(Session {
        agent,
        wire,
        talk,
        image,
        ended,
        ..
    }) = session
    else {
        return pending().await;
    };
    let from_agent = async {
        match agent {
            Some(agent) if !*ended => agent.next().await,
            _ => pending().await,
        }
    };
    let from_wire = async {
        match wire {
            Some(wire) => wire.next().await,
            None => pending().await,
        }
    };
    let given_up = async {
        match talk {
            Talk::Deciding(_, reply) => reply.abandoned().await,
            _ => pending().await,
        }
    };
    tokio::select! {
        event = from_agent => Incoming::Agent(event),
        event = from_wire => Incoming::Wire(event),
        news = image.next() => news,
        () = given_up => Incoming::GivenUp,
    }
}

/// Convite aceito, com o contato ainda aberto para a proposta.
pub(crate) struct Accepted {
    client: Client,
    id: SessionId,
    granted: Granted,
}

async fn ask(
    interface: Interface,
    addresses: Vec<SocketAddr>,
    me: Arc<Identity>,
    peer: PeerId,
    wants: Grants,
    clock: Clock,
) -> Result<Accepted, Failure> {
    let mut found = None;
    let mut trouble = None;
    for address in addresses {
        match Client::connect(&interface, address, &me, Expect::Peer(peer)).await {
            Ok(client) => {
                found = Some(client);
                break;
            }
            // O primeiro endereço é o mais provável, então o erro dele é o que mais explica.
            Err(error) => trouble = trouble.or(Some(error)),
        }
    }
    let mut client = found.ok_or_else(|| trouble.map_or(Failure::NotFound, Failure::Lan))?;
    let (inviting, invite) = Inviting::new(&me, peer, wants, Route::LanOnly, clock.now())?;
    let id = inviting.session();
    let answer = client.ask(Topic::Invite, invite).await?;
    match inviting.reply(&me, &answer, clock.now())? {
        Answer::Granted(granted) => Ok(Accepted {
            client,
            id,
            granted,
        }),
        Answer::Refused(reason) => Err(Failure::Refused(reason)),
    }
}

async fn propose(
    mut client: Client,
    granted: Granted,
    interface: Interface,
    me: Arc<Identity>,
    generation: u32,
    clock: Clock,
) -> Result<(Agreement, Wire), Failure> {
    let (proposal, sdp) = Wire::offer(&interface, granted.grants().video)?;
    let (offering, offer) = granted.offer(&me, generation, Sdp(sdp))?;
    let answer = client.ask(Topic::Offer, offer).await?;
    let agreement = offering.answer(&me, &answer, clock.now())?;
    let wire = proposal.accept(&agreement.remote.0)?;
    Ok((agreement, wire))
}

impl Core {
    fn new_session(
        &self,
        epoch: Epoch,
        role: Role,
        peer: PeerId,
        grants: Grants,
        path: Path,
        talk: Talk,
    ) -> Session {
        let nickname = self.peers.get(&peer).map(|p| p.nickname.clone());
        Session {
            epoch,
            role,
            peer,
            nickname: nickname.unwrap_or_default(),
            grants,
            direct_display: None,
            path,
            talk,
            id: None,
            address: None,
            generation: 0,
            wire: None,
            agent: None,
            #[cfg(target_os = "macos")]
            _activity: None,
            open: false,
            prepared: false,
            asked: false,
            admitted: false,
            ended: false,
            heard: Instant::now(),
            setup: None,
            held: Vec::new(),
            rehearsal: None,
            waiting: None,
            mode: PointerMode::Relative,
            limitations: Vec::new(),
            monitors: (0, Vec::new()),
            image: Image::default(),
            rtt: None,
            since: None,
            failure: None,
            ending: None,
        }
    }

    pub(crate) fn session_view(&self) -> Option<SessionView> {
        let session = self.session.as_ref()?;
        let stage = match (self.machine.state(), session.role) {
            (State::Local, _) => return None,
            (State::Validating, Role::Controller) => Stage::Asking,
            (State::Validating, Role::Receiver) if matches!(session.talk, Talk::Calling { .. }) => {
                Stage::Connecting
            }
            (State::Validating, Role::Receiver) => Stage::Invited,
            (State::Ready, _) if !session.open => Stage::Connecting,
            (State::Ready, _) => Stage::Ready,
            (State::Armed, _) => Stage::Arming,
            (State::Active, _) => Stage::Active,
            (State::Leaving, _) => Stage::Leaving,
        };
        let reach = session.contact().map(|contact| contact.reach);
        Some(SessionView {
            reach,
            route: reach.and_then(|_| session.wire.as_ref()?.route_kind()),
            role: session.role,
            peer: session.peer,
            nickname: session.nickname.clone(),
            stage,
            grants: session.grants,
            proven: self.has_proven(),
            rehearsal: session.rehearsal,
            waiting: session.waiting,
            mode: match stage {
                Stage::Ready if session.can_point() => PointerMode::Absolute,
                _ => session.mode,
            },
            limitations: session.limitations.clone(),
            monitors: session.monitors.clone(),
            image: session.image_view(),
            rtt: session.rtt,
            until: self.machine.next_deadline().map(|at| self.clock.at(at)),
            since: session.since,
        })
    }

    /// Se a tecla de saída foi comprovada e nenhum ensaio começou depois.
    fn has_proven(&self) -> bool {
        let last = |s: &Session| {
            s.role == Role::Receiver || matches!(s.rehearsal, Some(Rehearsal::Proven))
        };
        self.machine.view().session.is_some_and(|s| s.exit_proven)
            && self.session.as_ref().is_some_and(last)
    }

    /// Se quem controla este computador pode estar por trás de um clique na janela.
    pub(crate) fn has_remote_hands(&self) -> bool {
        let receiving = |s: &Session| s.role == Role::Receiver && s.open;
        self.session.as_ref().is_some_and(receiving)
            || self.quarantine.is_some_and(|until| Instant::now() < until)
    }

    /// Começa uma sessão na máquina de estados, se nenhuma existir.
    fn begin(&mut self, role: Role, peer: PeerId) -> Option<Epoch> {
        let now = self.clock.mono();
        let effects = self.machine.handle(now, Step::Begin { role, peer });
        effects.iter().find_map(|effect| match effect {
            Effect::Validate { epoch, .. } => Some(*epoch),
            _ => None,
        })
    }

    /// Pede para controlar um par.
    pub(crate) fn connect(&mut self, peer: PeerId, at: Option<SocketAddr>, video: bool) {
        let wants = Grants {
            input: true,
            video: video && !self.decodes.is_empty(),
        };
        self.invite_local(peer, at, wants);
    }

    /// Pede só a imagem. Para controlar é preciso outro convite, assinado de novo.
    pub(crate) fn view_screen(&mut self, peer: PeerId, at: Option<SocketAddr>) {
        if self.decodes.is_empty() {
            return self.problem(Failure::Other(
                "Este computador não consegue abrir a imagem da tela.".into(),
            ));
        }
        let wants = Grants {
            input: false,
            video: true,
        };
        self.invite_local(peer, at, wants);
    }

    fn invite_local(&mut self, peer: PeerId, at: Option<SocketAddr>, wants: Grants) {
        if self.online.started() {
            return;
        }
        if self.session.is_some() || self.is_meeting() || self.peers.get(&peer).is_none() {
            return;
        }
        let Some(interface) = self.network() else {
            return self.problem(Failure::NoNetwork);
        };
        let addresses = match at {
            Some(address) => vec![address],
            None => addresses_of(&peer, &self.peers, &self.spotted()),
        };
        if addresses.is_empty() {
            return self.problem(Failure::NotFound);
        }
        let Some(epoch) = self.begin(Role::Controller, peer) else {
            return;
        };
        self.notice = None;
        self.outcome = None;
        let me = Arc::clone(&self.me);
        let asking = ask(interface.clone(), addresses, me, peer, wants, self.clock);
        let inside = self.inside.clone();
        let task = Task::spawn(async move {
            let _ = inside.send(Inside::Answered(epoch, asking.await));
        });
        let talk = Talk::Calling { _task: task };
        self.session = Some(self.new_session(
            epoch,
            Role::Controller,
            peer,
            wants,
            Path::Lan(interface),
            talk,
        ));
    }

    fn session_of(&mut self, epoch: Epoch) -> Option<&mut Session> {
        self.session.as_mut().filter(|s| s.epoch == epoch)
    }

    /// O par respondeu ao convite, ou o contato falhou.
    pub(crate) fn answered(&mut self, epoch: Epoch, answer: Result<Accepted, Failure>) {
        if self.session_of(epoch).is_none() {
            return;
        }
        let accepted = match answer {
            Ok(accepted) => accepted,
            Err(failure @ Failure::Refused(_)) => return self.stop(Cause::Refused, Some(failure)),
            Err(failure) => return self.stop(Cause::LinkLost, Some(failure)),
        };
        let Accepted {
            client,
            id,
            granted,
        } = accepted;
        let grants = granted.grants();
        if let Some(session) = self.session_of(epoch) {
            session.id = Some(id);
            session.address = Some(client.address());
            // Só uma pista para a próxima vez: não gravar não atrapalha esta sessão.
            let _ = self.peers.set_hint(&client.peer(), client.address());
        }
        if !self.authorize(epoch, grants, None) {
            return;
        }
        let (me, clock) = (Arc::clone(&self.me), self.clock);
        let inside = self.inside.clone();
        if let Some(session) = self.session_of(epoch) {
            let Some(interface) = session.local().cloned() else {
                return;
            };
            let proposing = propose(client, granted, interface, me, epoch.get(), clock);
            session.talk = Talk::Calling {
                _task: Task::spawn(async move {
                    let _ = inside.send(Inside::Agreed(epoch, Box::new(proposing.await)));
                }),
            };
        }
    }

    /// As duas pontas combinaram a conexão.
    pub(crate) fn agreed(&mut self, epoch: Epoch, result: Result<(Agreement, Wire), Failure>) {
        let ready = self.machine.state() == State::Ready;
        let Some(session) = self.session_of(epoch) else {
            return;
        };
        match result {
            Ok((agreement, wire)) if ready => session.connect(&agreement, wire),
            Ok(_) => self.stop(Cause::Protocol, None),
            Err(failure @ Failure::Refused(_)) => self.stop(Cause::Refused, Some(failure)),
            Err(failure) => self.stop(Cause::LinkLost, Some(failure)),
        }
    }

    /// Um par pede para controlar este computador.
    pub(crate) fn invited(&mut self, request: Request) {
        let Some(interface) = self.reception.as_ref().map(|r| r.interface().clone()) else {
            return;
        };
        let now = self.clock.now();
        let trusted = |id: &PeerId| self.peers.get(id).is_some();
        let invited = match Invited::open(&self.me, &request.body, trusted, &mut self.seen, now) {
            Ok(i) if i.peer() == request.from && i.route() == Route::LanOnly => i,
            // De outra chave que não a provada na conexão, ou por um caminho que não é este.
            Ok(_) => return,
            Err(error) => return self.problem(error.into()),
        };
        let peer = invited.peer();
        self.pending_display = None;
        let epoch = match self.is_meeting() {
            true => None,
            false => self.begin(Role::Receiver, peer),
        };
        let Some(epoch) = epoch else {
            let refusal = invited.refuse(&self.me, RefusalReason::Busy);
            return request.reply.send(refusal);
        };
        self.notice = None;
        self.outcome = None;
        let (id, wants) = (invited.session(), invited.wants());
        // O convite já passou pela identificação TLS, assinatura, rota e
        // proteção contra repetição. Um pareamento por si só não autoriza.
        // Uma permissão para outro uso não dispensa a decisão local.
        let direct = self.direct_grant(&peer).filter(|grant| {
            if wants.input {
                grant.input
            } else {
                grant.monitor.is_some()
            }
        });
        let talk = Talk::Deciding(invited, request.reply);
        let mut session = self.new_session(
            epoch,
            Role::Receiver,
            peer,
            wants,
            Path::Lan(interface),
            talk,
        );
        session.id = Some(id);
        session.direct_display = direct.and_then(|grant| grant.monitor);
        self.session = Some(session);
        if let Some(grant) = direct {
            self.decide(Some(Grants {
                input: wants.input,
                video: wants.video && grant.monitor.is_some(),
            }));
        }
    }

    /// Se o sistema já disse que não aceita entrada deste programa.
    fn cannot_receive(&self) -> bool {
        let check = |a: &crate::Abilities| {
            a.list.iter().any(|c| {
                c.function == Function::Receive
                    && matches!(
                        c.availability,
                        Availability::Unavailable(_) | Availability::Denied | Availability::Revoked
                    )
            })
        };
        self.abilities.as_ref().is_some_and(check)
    }

    /// Resposta da pessoa daqui a um pedido.
    pub(crate) fn decide(&mut self, grants: Option<Grants>) {
        let Some(session) = self
            .session
            .as_ref()
            .filter(|s| matches!(s.talk, Talk::Deciding(..) | Talk::OnlineDecision(..)))
        else {
            return;
        };
        let Some(grants) = grants.filter(|g| g.input == session.grants.input) else {
            return self.stop(Cause::Refused, None);
        };
        let grants = Grants {
            input: grants.input,
            video: grants.video && session.grants.video && !self.encodes.is_empty(),
        };
        if !grants.input && (!grants.video || session.local().is_none()) {
            return self.stop(Cause::Refused, None);
        }
        if grants.input && self.cannot_receive() {
            return self.stop(Cause::DeviceLost, Some(Failure::CannotReceive));
        }
        // O agente também supervisiona a sessão só de vídeo, sem abrir dispositivos.
        if !self.start_agent() {
            return;
        }
        let now = self.clock.now();
        let Some(session) = &mut self.session else {
            return;
        };
        let epoch = session.epoch;
        let (invited, reply) = match std::mem::replace(&mut session.talk, Talk::Settled) {
            Talk::Deciding(invited, reply) => (invited, reply),
            Talk::OnlineDecision(invited, dialog) => {
                match invited.grant(&self.me, grants, now) {
                    Ok((awaiting, bytes)) => {
                        session.setup = Some(Instant::now() + SETUP_LIFETIME);
                        session.talk = dialog.answer(awaiting, bytes, grants);
                    }
                    Err(error) => self.stop(Cause::Expired, Some(error.into())),
                }
                return;
            }
            _ => return,
        };
        match invited.grant(&self.me, grants, now) {
            Ok((awaiting, bytes)) => {
                reply.send(bytes);
                session.talk = Talk::Awaiting(awaiting);
                self.authorize(epoch, grants, None);
            }
            Err(error) => self.stop(Cause::Expired, Some(error.into())),
        }
    }

    fn start_agent(&mut self) -> bool {
        // Quem ainda insiste em soltar uma tecla da sessão anterior soltaria também a desta.
        if let Some(releasing) = self.releasing.take() {
            releasing.abort();
        }
        match Worker::start(&*self.launcher) {
            Ok(agent) => {
                if let Some(session) = &mut self.session {
                    session.agent = Some(agent);
                    #[cfg(target_os = "macos")]
                    {
                        session._activity = Some(kkvm_platform_macos::input_activity());
                    }
                }
                true
            }
            Err(_) => {
                self.stop(Cause::ProcessLost, Some(Failure::NoAgent));
                false
            }
        }
    }

    /// Registra a autorização. Devolve falso se a sessão acabou aqui.
    fn authorize(
        &mut self,
        epoch: Epoch,
        grants: Grants,
        lease: Option<kkvm_session::Lease>,
    ) -> bool {
        let Some(session) = self.session_of(epoch) else {
            return false;
        };
        if session.contact().is_some() != lease.is_some() {
            return false;
        }
        // A resposta pode omitir o vídeo opcional do controle, mas não
        // trocar uma modalidade de convite pela outra.
        if grants.input != session.grants.input {
            self.stop(Cause::Protocol, None);
            return false;
        }
        if session.agent.is_none() && !self.start_agent() {
            return false;
        }
        if let Some(session) = &mut self.session {
            session.grants = grants;
            session
                .setup
                .get_or_insert_with(|| Instant::now() + SETUP_LIFETIME);
        }
        self.drive(&[Step::Authorized {
            epoch,
            grants,
            lease,
        }]);
        self.machine.state() == State::Ready
    }

    /// Quem controla propõe a conexão.
    pub(crate) fn offered(&mut self, request: Request) {
        let now = self.clock.now();
        let Some(session) = self.session.as_mut().filter(|s| s.peer == request.from) else {
            return;
        };
        let awaiting = match std::mem::replace(&mut session.talk, Talk::Settled) {
            Talk::Awaiting(awaiting) => awaiting,
            other => {
                session.talk = other;
                return;
            }
        };
        let Some(interface) = session.local() else {
            return;
        };
        let video = session.grants.video;
        let answered = (|| {
            let offered = awaiting.offer(&self.me, &request.body, now)?;
            let remote = &offered.agreement().remote.0;
            let (wire, sdp) = Wire::answer(interface, video, remote)?;
            let (agreement, bytes) = offered.answer(&self.me, Sdp(sdp))?;
            Ok::<_, Failure>((agreement, wire, bytes))
        })();
        match answered {
            Ok((agreement, wire, bytes)) => {
                request.reply.send(bytes);
                session.connect(&agreement, wire);
            }
            Err(failure) => self.stop(Cause::Protocol, Some(failure)),
        }
    }

    /// Quem pediu desistiu depois de autorizado.
    pub(crate) fn cancelled(&mut self, request: Request) {
        let valid = self.session.as_ref().is_some_and(|s| {
            let signed = |id| is_cancel(&self.me, &s.peer, id, &request.body);
            !s.open
                && s.local().is_some()
                && s.role == Role::Receiver
                && s.peer == request.from
                && s.id.is_some_and(signed)
        });
        if valid {
            request.reply.send(Vec::new());
            self.stop(Cause::PeerStop, None);
        }
    }

    pub(crate) fn incoming(&mut self, incoming: Incoming) {
        match incoming {
            Incoming::Agent(Some(event)) => self.agent_says(event),
            Incoming::Agent(None) => {
                self.lose_agent();
                self.stop(Cause::ProcessLost, None);
            }
            Incoming::Wire(LinkEvent::Packet(lane, bytes)) => {
                if let Some(session) = &mut self.session {
                    session.order(Order::Packet(lane, Bytes(bytes)));
                }
            }
            Incoming::Wire(LinkEvent::Up) => self.connected(),
            Incoming::Wire(LinkEvent::Down(down)) => self.disconnected(down),
            Incoming::Wire(event) => {
                if let Some(session) = &mut self.session {
                    match event {
                        LinkEvent::Image {
                            frame,
                            time,
                            contiguous,
                        } => session.image.push(frame, time, contiguous),
                        LinkEvent::Refresh => session.image.refresh(),
                        LinkEvent::Room => session.image.make_room(),
                        LinkEvent::Measure(measure) => {
                            if let Some(wire) = &mut session.wire {
                                self.dirty |= session.image.measure(measure, wire);
                            }
                        }
                        LinkEvent::Up | LinkEvent::Down(_) | LinkEvent::Packet(..) => {}
                    }
                }
            }
            Incoming::Shared(news) => self.shared(news),
            Incoming::Watched(news) => self.watched(news),
            Incoming::GivenUp => self.given_up(),
        }
    }

    /// Quem pediu foi embora antes da resposta: desistiu, ou o prazo de lá venceu.
    fn given_up(&mut self) {
        let now = self.clock.mono();
        let left = self
            .machine
            .next_deadline()
            .map(|at| at.saturating_sub(now));
        self.stop(
            match left.is_some_and(|left| left < HEAD_START) {
                true => Cause::Expired,
                false => Cause::PeerStop,
            },
            None,
        );
    }

    fn connected(&mut self) {
        let key = self.settings.exit_key;
        let Some(session) = &mut self.session else {
            return;
        };
        let epoch = session.epoch;
        self.online.connected = session.contact().is_some();
        // Se a janela já estava coberta, conte o prazo para restaurar o
        // aviso a partir de quando ele passou a ser necessário.
        if session.role == Role::Receiver && self.hidden.is_some() {
            self.hidden = Some(Instant::now());
        }
        session.open = true;
        session.setup = None;
        session.heard = Instant::now();
        let opening = Opening {
            role: session.role,
            generation: session.generation,
            key,
        };
        session.order(if session.grants.input {
            Order::Open(opening)
        } else {
            Order::OpenVideo(opening)
        });
        // Ninguém mais precisa encontrar este computador, nem ele aos outros.
        self.reception = None;
        self.search = None;
        self.typed = None;
        self.drive(&[Step::TransportUp { epoch }]);
        self.beat();
        self.ask_for_image();
    }

    fn disconnected(&mut self, down: Down) {
        let open = self.session.as_ref().is_some_and(|s| s.open);
        let cause = match down {
            Down::Remote => Cause::PeerStop,
            Down::ExtraChannel | Down::Malformed => Cause::Protocol,
            _ => Cause::LinkLost,
        };
        let failure = match self.session.as_ref().filter(|s| s.contact().is_some()) {
            Some(session) if matches!(down, Down::PathLost | Down::Stalled) => session
                .wire
                .as_ref()
                .map(|wire| Failure::Path(wire.troubles())),
            Some(_) => None,
            None => (!open && cause == Cause::LinkLost).then_some(Failure::NoDirectPath),
        };
        self.stop(cause, failure);
    }

    fn agent_says(&mut self, event: Event) {
        let Some(session) = &mut self.session else {
            return;
        };
        session.heard = Instant::now();
        let epoch = session.epoch;
        match event {
            // O caminho quente: nada além de repassar.
            Event::Packet(lane, bytes) => {
                if let Some(wire) = &mut session.wire {
                    // Uma recusa vem seguida do fim da conexão, que é tratado lá.
                    let _ = wire.send(lane, &bytes.0);
                }
                return;
            }
            Event::Holding(held, down) => {
                session.held.retain(|h| *h != held);
                if down {
                    session.held.push(held);
                }
                return;
            }
            Event::Alive(_, micros) => {
                let rtt = (micros > 0).then(|| Duration::from_micros(micros.into()));
                if let Some(rtt) = rtt {
                    session.image.feel(rtt);
                }
                if self.rtt_shown.elapsed() < Duration::from_millis(500) || rtt == session.rtt {
                    return;
                }
                session.rtt = rtt;
                self.rtt_shown = Instant::now();
            }
            Event::Prepared(limitations) => {
                session.limitations = limitations;
                session.prepared = true;
                if session.role == Role::Receiver {
                    if session.grants.input {
                        self.drive(&[Step::ExitProven { epoch }]);
                    }
                    self.share_image();
                }
            }
            Event::Rehearsal(step) => {
                session.rehearsal = Some(step);
                if step == Rehearsal::Proven {
                    self.drive(&[Step::ExitProven { epoch }]);
                }
            }
            Event::Waiting(what) => session.waiting = Some(what),
            Event::Asked => {
                session.asked = true;
                self.admit();
            }
            Event::Active => self.activated(epoch),
            Event::Heard(Body::Geometry {
                geometry,
                count,
                monitor,
            }) => {
                let (current, monitors) = &mut session.monitors;
                if *current != geometry || monitors.len() >= count.into() {
                    if !monitors.is_empty() {
                        session.image.unsettle();
                    }
                    *current = geometry;
                    monitors.clear();
                }
                monitors.push(monitor);
                session.look();
            }
            Event::Heard(Body::Video(step)) => self.image_step(step),
            Event::Heard(_) | Event::Cursor(..) | Event::Capabilities(..) => return,
            Event::Ended(ending) => {
                session.ended = true;
                session.ending = Some(ending);
                let held = std::mem::take(&mut session.held);
                self.stop(cause_of(&ending), None);
                if ending.failed > 0 {
                    self.release(held);
                }
            }
        }
        self.dirty = true;
    }

    /// Admite a entrada, se o par já pediu e não há seletor à espera da pessoa daqui. Com um aberto, quem
    /// controla poderia responder por ela.
    pub(crate) fn admit(&mut self) {
        let due =
            |s: &&mut Session| s.grants.input && s.asked && !s.admitted && !s.image.is_choosing();
        if let Some(session) = self.session.as_mut().filter(due) {
            session.admitted = true;
            session.order(Order::Admit);
        }
    }

    /// O processo de entrada admitiu a entrada. Se a máquina não concorda, ela vence.
    fn activated(&mut self, epoch: Epoch) {
        let ready = Step::DeviceReady {
            epoch,
            neutral: true,
        };
        match self.session.as_ref().map(|s| s.role) {
            // Em quem recebe, quem pede para começar é o par, dentro do que a pessoa já aceitou.
            Some(Role::Receiver) => self.drive(&[Step::Arm { over_image: false }, ready]),
            _ => self.drive(&[ready]),
        }
        if self.machine.state() != State::Active {
            return self.stop(Cause::Protocol, None);
        }
        if let Some(session) = &mut self.session {
            session.waiting = None;
            session.since = Some(Instant::now());
        }
    }

    pub(crate) fn order_agent(&mut self, order: Order) {
        if let Some(session) = self.session.as_mut().filter(|s| s.open) {
            session.order(order);
        }
    }

    /// Ensaia a tecla de saída.
    pub(crate) fn rehearse(&mut self) {
        if self.machine.state() != State::Ready {
            return;
        }
        if let Some(session) = &mut self.session
            && session.open
            && session.grants.input
            && session.role == Role::Controller
            && !matches!(
                session.rehearsal,
                Some(Rehearsal::Listening | Rehearsal::Pressed)
            )
        {
            session.rehearsal = None;
            session.order(Order::Rehearse);
        }
    }

    /// Começa a controlar. Sem conexão, sem ensaio ou com a outra pessoa ainda escolhendo o que mostrar, nada
    /// acontece.
    pub(crate) fn arm(&mut self, mode: PointerMode) {
        let over_image = mode == PointerMode::Absolute;
        let can = |s: &Session| {
            let sees = !over_image || s.can_point();
            s.grants.input && s.role == Role::Controller && !s.image.is_choosing() && sees
        };
        if !self.session.as_ref().is_some_and(can) || !self.has_proven() || !self.focused {
            return;
        }
        let step = Step::Arm { over_image };
        let effects = self.machine.handle(self.clock.mono(), step);
        let starts = |e: &Effect| matches!(e, Effect::StartDevice { .. });
        if effects.iter().any(starts) {
            if let Some(session) = &mut self.session {
                session.mode = mode;
            }
            self.order_agent(Order::Arm(mode));
        }
        self.carry_out(&effects);
    }

    /// A pessoa daqui encerra.
    pub(crate) fn stop_here(&mut self) {
        let cause = match self.machine.state() {
            State::Active => Cause::LocalStop,
            _ => Cause::Cancelled,
        };
        self.stop(cause, None);
    }

    /// A janela saiu da frente ou deixou de ser vista.
    pub(crate) fn window(&mut self, focused: bool, visible: bool) {
        self.focused = focused;
        self.hidden = match visible {
            true => None,
            false => self.hidden.or(Some(Instant::now())),
        };
        let captures = |s: &Session| s.role == Role::Controller;
        let controlling = self.session.as_ref().is_some_and(captures)
            && matches!(self.machine.state(), State::Armed | State::Active);
        // Ali o sistema entrega a entrada ao programa e tira o foco da janela como parte da captura.
        let expected = self
            .abilities
            .as_ref()
            .is_some_and(|a| matches!(a.session, SessionKind::Wayland | SessionKind::X11));
        if controlling && (!visible || (!focused && !expected)) {
            self.stop(Cause::LocalStop, Some(Failure::WindowLost));
        }
    }

    /// Encerra. Vale em qualquer etapa, e a primeira causa é a que fica.
    pub(crate) fn stop(&mut self, cause: Cause, failure: Option<Failure>) {
        if self.machine.state() != State::Leaving
            && let Some(session) = &mut self.session
        {
            session.failure = failure;
        }
        self.drive(&[Step::Stop(cause)]);
    }

    /// Entrega acontecimentos à máquina e executa o que ela manda, na ordem.
    pub(crate) fn drive(&mut self, steps: &[Step]) {
        let effects = self.machine.handle_batch(self.clock.mono(), steps);
        self.carry_out(&effects);
    }

    fn carry_out(&mut self, effects: &[Effect]) {
        self.dirty |= !effects.is_empty();
        let cause = effects.iter().find_map(|effect| match effect {
            Effect::NotifyPeer { cause, .. } => Some(*cause),
            _ => None,
        });
        for effect in effects {
            match effect {
                Effect::CloseAdmission { .. } => {
                    self.close_admission(cause);
                    self.close_image();
                }
                Effect::StopVideo { .. } => self.close_image(),
                Effect::NotifyPeer { cause, .. } => self.tell_peer(*cause),
                Effect::KillAgent { .. } => self.lose_agent(),
                Effect::Ended { cause, .. } => self.finish(*cause),
                // O processo de entrada devolve o uso local por conta própria, e a conexão só fecha depois das
                // últimas palavras dele.
                Effect::ReleaseDevice { .. } | Effect::CloseTransport { .. } => {}
                // Tratados por quem os provocou.
                Effect::Validate { .. }
                | Effect::OpenTransport { .. }
                | Effect::StartDevice { .. }
                | Effect::AdmitInput { .. }
                | Effect::Busy { .. } => {}
            }
        }
        // Sem um processo a esperar, a limpeza já acabou.
        if self.machine.state() == State::Leaving
            && let Some(session) = &self.session
            && (!session.open || session.ended)
        {
            let epoch = session.epoch;
            self.drive(&[Step::Cleaned { epoch }]);
        }
    }

    fn close_admission(&mut self, cause: Option<Cause>) {
        if let Some(session) = &mut self.session
            && session.open
            && !session.ended
        {
            let reason = reason_of(cause.unwrap_or(Cause::LocalStop), session.role);
            session.order(Order::Stop(reason));
        }
    }

    /// Avisa o par enquanto o processo de entrada ainda não abriu a sessão. Depois disso, é ele quem avisa.
    fn tell_peer(&mut self, cause: Cause) {
        let Some(session) = self.session.as_mut().filter(|s| !s.open) else {
            return;
        };
        let talk = std::mem::replace(&mut session.talk, Talk::Settled);
        if cause == Cause::Expired {
            session.failure = match talk {
                Talk::Calling { .. } => Some(Failure::Refused(RefusalReason::TimedOut)),
                Talk::Deciding(..) | Talk::OnlineDecision(..) => Some(Failure::Unanswered),
                Talk::Awaiting(_) | Talk::Settled => session.failure.take(),
            };
        }
        if let Path::Internet(contact) = &mut session.path {
            contact.goodbye(talk, &self.me, session.role, cause);
            return;
        }
        match talk {
            Talk::Deciding(invited, reply) => {
                let reason = match cause {
                    Cause::Expired => RefusalReason::TimedOut,
                    Cause::DeviceLost | Cause::ProcessLost => RefusalReason::Unable,
                    _ => RefusalReason::Declined,
                };
                reply.send(invited.refuse(&self.me, reason));
            }
            Talk::Calling { .. } | Talk::Settled if session.role == Role::Controller => {
                // Só com o convite já aceito: antes, desligar basta.
                let (Some(id), Some(address)) = (session.id, session.address) else {
                    return;
                };
                let Some(interface) = session.local().cloned() else {
                    return;
                };
                let peer = session.peer;
                let me = Arc::clone(&self.me);
                self.farewells.spawn_local(async move {
                    let telling = async {
                        let expect = Expect::Peer(peer);
                        let mut client = Client::connect(&interface, address, &me, expect).await?;
                        client.ask(Topic::Cancel, cancel(&me, peer, id)).await
                    };
                    let _ = timeout(Duration::from_secs(2), telling).await;
                });
            }
            _ => {}
        }
    }

    /// O processo de entrada morreu ou travou. O que ele deixou pressionado aqui, outro solta.
    fn lose_agent(&mut self) {
        let Some(session) = &mut self.session else {
            return;
        };
        session.ended = true;
        if let Some(mut agent) = session.agent.take() {
            agent.kill();
        }
        let held = std::mem::take(&mut session.held);
        if !held.is_empty() {
            self.release(held);
        }
    }

    /// Pede a um processo novo que solte o que ficou pressionado. Ele insiste até conseguir, até começar outra
    /// sessão ou até o programa fechar.
    fn release(&mut self, held: Vec<Held>) {
        let Ok(mut agent) = Worker::start(&*self.launcher) else {
            self.notice = Some(Notice::StuckKeys);
            return;
        };
        agent.send(Order::Release(held));
        let inside = self.inside.clone();
        self.releasing = Some(self.farewells.spawn_local(async move {
            let mut releasing = pin!(async {
                loop {
                    match agent.next().await {
                        Some(Event::Ended(ending)) => return ending.failed == 0,
                        Some(_) => {}
                        None => return false,
                    }
                }
            });
            let released = match timeout(RELEASE, &mut releasing).await {
                Ok(released) => released,
                Err(_) => {
                    let _ = inside.send(Inside::Released(false));
                    releasing.await
                }
            };
            let _ = inside.send(Inside::Released(released));
        }));
    }

    fn finish(&mut self, cause: Cause) {
        let Some(session) = self.session.take() else {
            return;
        };
        if session.role == Role::Receiver && session.open {
            self.quarantine = Some(Instant::now() + QUARANTINE);
        }
        self.outcome = Some(Outcome {
            online: session.contact().is_some(),
            role: session.role,
            peer: session.peer,
            nickname: session.nickname,
            started: session.since.is_some(),
            cause,
            failure: session.failure,
            ending: session.ending,
            image: session.image.ended,
        });
        if let Path::Internet(contact) = session.path
            && let Some(account) = self.online.take()
        {
            self.farewells.spawn_local(contact.close(account));
        }
        if let Some(wire) = session.wire {
            self.farewells.spawn_local(say_last(wire));
        }
        if let Some(agent) = session.agent {
            tokio::task::spawn_local(see_off(agent));
        }
        self.dirty = true;
    }

    /// Prova ao processo de entrada que o painel continua andando.
    fn beat(&mut self) {
        self.nudge = true;
        self.turns = self.turns.wrapping_add(1);
        let beat = Beat {
            interface: self.beats.load(std::sync::atomic::Ordering::Relaxed),
            network: self.turns,
        };
        self.order_agent(Order::Alive(beat));
    }

    /// Cobra os prazos.
    pub(crate) fn check_session(&mut self) {
        let Some(session) = &self.session else {
            return;
        };
        let running = session.open && !session.ended;
        if running && session.heard.elapsed() > SILENCE {
            self.lose_agent();
            return self.stop(Cause::ProcessLost, None);
        }
        if session.setup.is_some_and(|until| Instant::now() >= until) {
            // O contato por TCP deu certo. Se já havia conexão a abrir, foi o UDP que não passou.
            let failure = match session.wire {
                Some(ref wire) if session.contact().is_some() => Failure::Path(wire.troubles()),
                Some(_) => Failure::NoDirectPath,
                None => Failure::Refused(RefusalReason::TimedOut),
            };
            return self.stop(Cause::LinkLost, Some(failure));
        }
        let unseen = self.hidden.is_some_and(|since| since.elapsed() > UNSEEN);
        if running && session.role == Role::Receiver && unseen {
            return self.stop(Cause::LocalStop, Some(Failure::WarningHidden));
        }
        if running {
            self.beat();
            self.check_image();
        }
        self.drive(&[Step::Tick]);
    }
}

impl Session {
    pub fn local(&self) -> Option<&Interface> {
        match &self.path {
            Path::Lan(interface) => Some(interface),
            Path::Internet(_) => None,
        }
    }

    fn contact(&self) -> Option<&Contact> {
        match &self.path {
            Path::Lan(_) => None,
            Path::Internet(contact) => Some(contact),
        }
    }

    pub fn is_with(&self, peer: &PeerId) -> bool {
        self.peer == *peer
    }

    fn connect(&mut self, agreement: &Agreement, wire: Wire) {
        self.talk = Talk::Settled;
        self.generation = agreement.generation;
        self.wire = Some(wire);
        self.setup = Some(Instant::now() + CONNECT);
    }

    pub fn order(&mut self, order: Order) {
        if let Some(agent) = self.agent.as_mut().filter(|_| !self.ended)
            && !agent.send(order)
        {
            // Não lê o que mandamos. Derrubar faz o sistema devolver o teclado e o mouse, e o fim dele chega
            // como qualquer outro.
            agent.kill();
        }
    }
}

/// Mantém a conexão o bastante para a última mensagem chegar, e fecha.
async fn say_last(mut wire: Wire) {
    let talking = async { while !matches!(wire.next().await, LinkEvent::Down(_)) {} };
    if timeout(LAST_WORDS, talking).await.is_ok() {
        return;
    }
    wire.close();
    let _ = timeout(CLOSING, wire.next()).await;
}

/// Espera o processo terminar sozinho.
async fn see_off(mut agent: Worker) {
    let ending = async { while agent.next().await.is_some() {} };
    if timeout(TAIL, ending).await.is_err() {
        agent.kill();
    }
}

/// Causa registrada quando foi o processo de entrada que encerrou.
fn cause_of(ending: &Ending) -> Cause {
    if ending.by_peer {
        return Cause::PeerStop;
    }
    match ending.reason {
        StopReason::ControllerExit | StopReason::ReceiverStop => Cause::LocalStop,
        StopReason::Revoked => Cause::Revoked,
        StopReason::Timeout | StopReason::Overload => Cause::LinkLost,
        StopReason::CaptureLost | StopReason::InjectionLost => Cause::DeviceLost,
        StopReason::SessionChanged => Cause::DesktopChanged,
        StopReason::LocalConflict => Cause::LocalConflict,
        StopReason::ProcessLost => Cause::ProcessLost,
        StopReason::ImageLost => Cause::VideoLost,
        StopReason::Protocol | StopReason::Incompatible => Cause::Protocol,
    }
}

/// Motivo que o par recebe quando a decisão é deste lado.
fn reason_of(cause: Cause, role: Role) -> StopReason {
    match (cause, role) {
        (Cause::Revoked, _) => StopReason::Revoked,
        (Cause::Expired | Cause::LeaseExpired | Cause::LinkLost | Cause::PeerStop, _) => {
            StopReason::Timeout
        }
        (Cause::DeviceLost, Role::Controller) => StopReason::CaptureLost,
        (Cause::DeviceLost, Role::Receiver) => StopReason::InjectionLost,
        (Cause::VideoLost, _) => StopReason::ImageLost,
        (Cause::DesktopChanged, _) => StopReason::SessionChanged,
        (Cause::ProcessLost, _) => StopReason::ProcessLost,
        (Cause::Protocol, _) => StopReason::Protocol,
        (Cause::LocalConflict, _) => StopReason::LocalConflict,
        (Cause::LocalStop | Cause::Cancelled | Cause::Refused, Role::Controller) => {
            StopReason::ControllerExit
        }
        (Cause::LocalStop | Cause::Cancelled | Cause::Refused, Role::Receiver) => {
            StopReason::ReceiverStop
        }
    }
}
