//! O laço que é dono de tudo o que muda. Nada aqui é compartilhado com outra thread.

use std::future::pending;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::AtomicU32;
use std::time::{Duration, Instant};

use kkvm_discovery::Sighting;
use kkvm_identity::Identity;
use kkvm_ipc::{Event, Order};
use kkvm_lan_signaling::{LanError, Request, Topic};
use kkvm_media::{Format, Studio};
use kkvm_net::{Interface, Kind, Wire};
use kkvm_pairing::{TrustStore, clean_nickname, short_id};
use kkvm_session::{Cause, Epoch, Machine, PeerId};
use kkvm_signaling_protocol::{Agreement, Seen};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::sync::watch;
use tokio::task::{AbortHandle, JoinSet};

use crate::lan::{self, Reception, Search, Spotted, Typed};
use crate::meeting::{self, Meeting, Met};
use crate::online::{Access, News};
use crate::process::Worker;
use crate::session::{self, Accepted, Session};
use crate::tasks::{Clock, Task};
use crate::view::{Abilities, Me, Notice, Outcome, Snapshot};
use crate::{Command, Config, Failure, Launcher, Settings};

/// Passo dos prazos e dos sinais de vida.
const TICK: Duration = Duration::from_millis(100);
/// Intervalo entre consultas às redes do computador.
const RELIST: Duration = Duration::from_secs(2);
/// Maior espera ao fechar o programa.
const GOODBYE: Duration = Duration::from_millis(1_500);
/// Tempo para uma resposta já escrita sair pela rede.
const FLUSH: Duration = Duration::from_millis(200);

/// Resultado de um trabalho feito à parte.
pub(crate) enum Inside {
    Online(u64, News),
    Leased(Epoch, kkvm_session::Grants, kkvm_online::Lease),
    Renewed(Epoch, Result<kkvm_online::Lease, kkvm_online::OnlineError>),
    Met(u32, Result<Met, Failure>),
    Decided(u32, SocketAddr, Result<Vec<u8>, LanError>),
    Answered(Epoch, Result<Accepted, Failure>),
    Agreed(Epoch, Box<Result<(Agreement, Wire), Failure>>),
    Identified(Asked, Result<PeerId, LanError>),
    Networks(Vec<Interface>),
    /// Formatos de imagem que este computador comprime e os que ele abre.
    Formats(Vec<Format>, Vec<Format>),
    /// Se outro processo já soltou o que uma sessão deixou pressionado.
    Released(bool),
}

/// De quem é uma resposta sobre quem está em um endereço.
pub(crate) enum Asked {
    /// De um anúncio, pelo identificador dele.
    Announced(String),
    /// Do endereço que a pessoa digitou.
    Typed(SocketAddr),
}

/// Processo que consulta as permissões, fora de qualquer sessão.
struct Doctor {
    worker: Worker,
    unanswered: u32,
}

/// Tudo o que o aplicativo sabe.
pub(crate) struct Core {
    pub me: Arc<Identity>,
    pub peers: TrustStore,
    pub settings: Settings,
    pub launcher: Box<dyn Launcher>,
    pub online: Access,
    pub cards: Arc<dyn Fn() -> Vec<Interface> + Send + Sync>,
    networks: Arc<dyn Fn() -> Vec<Interface> + Send + Sync>,
    port: u16,
    pub studio: Option<Arc<dyn Studio>>,
    video_checked: bool,
    /// Formatos de imagem que este computador comprime. Vazio até o sistema responder.
    pub encodes: Vec<Format>,
    /// Formatos de imagem que este computador abre.
    pub decodes: Vec<Format>,
    /// Chama a interface.
    pub notify: Arc<dyn Fn() + Send + Sync>,

    pub clock: Clock,
    pub inside: UnboundedSender<Inside>,
    /// Últimas mensagens a caminho. O programa espera por elas ao fechar.
    pub farewells: JoinSet<()>,
    /// Soltura do que a sessão anterior deixou pressionado.
    pub releasing: Option<AbortHandle>,
    /// Voltas do laço da interface.
    pub beats: Arc<AtomicU32>,
    /// Voltas deste laço.
    pub turns: u32,

    interfaces: Vec<Interface>,
    listing: Option<Task>,
    relist: Instant,
    pub reception: Option<Reception>,
    pub search: Option<Search>,
    /// Computador procurado pelo endereço.
    pub typed: Option<Typed>,
    pub meeting: Option<Meeting>,
    /// Pareamentos começados, para reconhecer uma resposta atrasada.
    pub tickets: u32,

    pub machine: Machine,
    pub seen: Seen,
    pub session: Option<Session>,
    pub rtt_shown: Instant,
    /// Até quando um clique na janela ainda pode ser de quem controlava.
    pub quarantine: Option<Instant>,
    /// Se a janela está na frente.
    pub focused: bool,
    /// Desde quando a janela não aparece.
    pub hidden: Option<Instant>,
    doctor: Option<Doctor>,

    pub abilities: Option<Abilities>,
    pub outcome: Option<Outcome>,
    pub notice: Option<Notice>,
    /// Há algo novo para mostrar.
    pub dirty: bool,
    /// A interface precisa provar que está viva.
    pub nudge: bool,
}

impl Core {
    pub fn new(config: Config, inside: UnboundedSender<Inside>, beats: Arc<AtomicU32>) -> Self {
        let interfaces = (config.networks)();
        Self {
            me: Arc::new(config.identity),
            peers: config.peers,
            settings: config.settings,
            launcher: config.launcher,
            online: Access::default(),
            cards: config.cards,
            networks: config.networks,
            port: config.port,
            video_checked: config.studio.is_none(),
            studio: config.studio,
            encodes: Vec::new(),
            decodes: Vec::new(),
            notify: config.notify,
            clock: Clock::start(),
            inside,
            farewells: JoinSet::new(),
            releasing: None,
            beats,
            turns: 0,
            interfaces,
            listing: None,
            relist: Instant::now() + RELIST,
            reception: None,
            search: None,
            typed: None,
            meeting: None,
            tickets: 0,
            machine: Machine::new(config.limits),
            seen: Seen::default(),
            session: None,
            rtt_shown: Instant::now(),
            quarantine: None,
            focused: true,
            hidden: None,
            doctor: None,
            abilities: None,
            outcome: None,
            notice: None,
            dirty: true,
            nudge: false,
        }
    }

    pub async fn run(
        mut self,
        mut commands: UnboundedReceiver<Command>,
        mut results: UnboundedReceiver<Inside>,
        view: watch::Sender<Arc<Snapshot>>,
    ) {
        self.examine(Order::Diagnose);
        self.list_formats();
        let mut tick = Instant::now();
        let mut closing = None;
        loop {
            let news = std::mem::take(&mut self.dirty);
            if news {
                view.send_replace(Arc::new(self.snapshot()));
            }
            if std::mem::take(&mut self.nudge) || news {
                (self.notify)();
            }
            tokio::select! {
                biased;
                command = commands.recv(), if closing.is_none() => match command {
                    Some(Command::Quit) | None => {
                        closing = Some(Instant::now() + GOODBYE);
                        self.wind_down();
                    }
                    Some(command) => self.obey(command),
                },
                incoming = session::next(&mut self.session) => self.incoming(incoming),
                Some(result) = results.recv() => self.finished(result),
                letter = self.online.next() => self.online_letter(letter),
                request = lan::request(&mut self.reception) => self.requested(request),
                () = meeting::given_up(&mut self.meeting) => self.visitor_left(),
                sighting = lan::sighting(&mut self.search) => self.sighted(sighting),
                event = answer(&mut self.doctor) => self.examined(event),
                () = tokio::time::sleep_until(tick.into()) => {}
            }
            // Fora do `select`, para uma rajada da rede não atrasar os prazos.
            if Instant::now() >= tick {
                self.tick();
                tick = Instant::now() + TICK;
            }
            if let Some(until) = closing {
                while self.farewells.try_join_next().is_some() {}
                let idle = self.session.is_none() && self.farewells.is_empty();
                if idle || Instant::now() >= until {
                    return;
                }
            }
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            me: Me {
                public_key: self.me.id(),
                nickname: self.settings.nickname.clone(),
                short_id: short_id(&self.me.id()),
                ephemeral: self.me.is_ephemeral(),
                exit_key: self.settings.exit_key,
            },
            interfaces: self.interfaces.clone(),
            interface: self.network().map(|i| i.name),
            searching: self.search.is_some(),
            online: self.online.view(),
            receiving: self.reception.as_ref().map(Reception::view),
            computers: lan::computers(&self.me.id(), &self.peers, &self.spotted()),
            pairing: self.meeting_view(),
            session: self.session_view(),
            outcome: self.outcome.clone(),
            abilities: self.abilities.clone(),
            notice: self.notice.clone(),
            locked: self.has_remote_hands(),
            video_checked: self.video_checked,
            can_show: !self.encodes.is_empty(),
            can_watch: !self.decodes.is_empty(),
        }
    }

    /// Computadores a mostrar além dos pareados. O endereço digitado vem primeiro.
    pub fn spotted(&self) -> Vec<&Spotted> {
        let announced = self.search.iter().flat_map(Search::spotted);
        let typed = self.typed.iter().map(Typed::spotted);
        typed.chain(announced).collect()
    }

    pub fn problem(&mut self, failure: Failure) {
        self.notice = Some(Notice::Problem(failure));
        self.dirty = true;
    }

    /// Rede em uso: a escolhida ou, sem escolha, a única placa. Nunca troca sozinha por outra.
    pub fn network(&self) -> Option<Interface> {
        let mut cards = self.interfaces.iter().filter(|i| i.kind != Kind::Virtual);
        let found = match &self.settings.network {
            Some(name) => self.interfaces.iter().find(|i| i.name == *name),
            None => cards.next().filter(|_| cards.next().is_none()),
        };
        found.cloned()
    }

    fn obey(&mut self, command: Command) {
        // Quem controla este computador também controla o ponteiro sobre esta janela.
        let harmless = matches!(
            command,
            Command::Stop
                | Command::GoOffline
                | Command::StopImage
                | Command::Window { .. }
                | Command::Dismiss
        );
        if self.has_remote_hands() && !harmless {
            return;
        }
        self.dirty = true;
        // Uma ação antiga da tela local não pode iniciar descoberta ou pareamento pela internet.
        if self.online.started()
            && matches!(
                command,
                Command::Network(_)
                    | Command::Search(_)
                    | Command::Look(_)
                    | Command::Receive { .. }
                    | Command::Pair(_)
                    | Command::Connect { .. }
            )
        {
            return;
        }
        match command {
            Command::GoOnline(profile) => self.go_online(profile),
            Command::SubmitCode(code) => self.submit_code(code),
            Command::RefreshOnline => self.update_online(None),
            Command::VisibleOnline(visible) => self.update_online(Some(visible)),
            Command::GoOffline => self.go_offline(),
            Command::ConnectOnline { peer, reach, video } => {
                self.connect_online(peer, reach, video)
            }
            Command::Rename(nickname) => {
                self.settings.set_nickname(&nickname);
                self.keep_settings();
                self.announce();
            }
            Command::ExitKey(key) if self.session.is_none() => {
                self.settings.set_exit_key(key);
                self.keep_settings();
            }
            Command::Network(name) if self.session.is_none() => {
                self.settings.network = Some(name);
                self.keep_settings();
                self.reception = None;
                self.typed = None;
                self.confirm(false);
                self.restart_search();
            }
            Command::Search(true) if self.search.is_none() => self.start_search(),
            Command::Search(false) => self.search = None,
            Command::Look(address) if self.session.is_none() => self.look(address),
            Command::Receive { pairing } => self.receive(pairing),
            Command::StopReceiving => self.reception = None,
            Command::Pair(address) => self.pair(address),
            Command::ConfirmPairing(accept) => self.confirm(accept),
            Command::RenamePeer(id, nickname) => self.rename_peer(&id, &nickname),
            Command::Forget(id) => self.forget(&id),
            Command::Connect { peer, at, video } => self.connect(peer, at, video),
            Command::Decide(grants) => self.decide(grants),
            Command::Rehearse => self.rehearse(),
            Command::KeySeen => self.order_agent(Order::Prove),
            Command::AskImage => self.ask_for_image(),
            Command::StopImage => self.stop_image(),
            Command::Canvas { width, height } => self.resize_image(width, height),
            Command::Arm(mode) => self.arm(mode),
            Command::Stop => self.stop_here(),
            Command::Window { focused, visible } => self.window(focused, visible),
            Command::Diagnose if self.session.is_none() => self.examine(Order::Diagnose),
            Command::Request(function) => self.examine(Order::Request(function)),
            Command::Dismiss => {
                self.notice = None;
                self.outcome = None;
            }
            // Não valem no estado atual.
            Command::ExitKey(_)
            | Command::Network(_)
            | Command::Search(true)
            | Command::Look(_)
            | Command::Diagnose
            | Command::Quit => {}
        }
    }

    fn finished(&mut self, result: Inside) {
        self.dirty = true;
        match result {
            Inside::Online(ticket, result) => self.online_result(ticket, result),
            Inside::Leased(epoch, grants, lease) => self.leased(epoch, grants, lease),
            Inside::Renewed(epoch, lease) => self.renewed(epoch, lease),
            Inside::Met(ticket, met) => self.met(ticket, met),
            Inside::Decided(ticket, address, answer) => self.host_decided(ticket, address, answer),
            Inside::Answered(epoch, answer) => self.answered(epoch, answer),
            Inside::Agreed(epoch, result) => self.agreed(epoch, *result),
            Inside::Identified(Asked::Announced(instance), who) => {
                if let Some(search) = &mut self.search {
                    search.identified(&instance, who);
                }
            }
            Inside::Identified(Asked::Typed(address), who) => self.found_at(address, who),
            Inside::Networks(found) => {
                self.listing = None;
                self.networks_are(found);
            }
            Inside::Formats(encodes, decodes) => {
                self.video_checked = true;
                (self.encodes, self.decodes) = (encodes, decodes);
            }
            Inside::Released(false) => self.notice = Some(Notice::StuckKeys),
            Inside::Released(true) => {
                if self.notice == Some(Notice::StuckKeys) {
                    self.notice = None;
                }
            }
        }
    }

    fn requested(&mut self, request: Request) {
        self.dirty = true;
        match request.topic {
            Topic::Pair => self.visited(request),
            Topic::Decide => self.visitor_decided(request),
            Topic::Invite => self.invited(request),
            Topic::Offer => self.offered(request),
            Topic::Cancel => self.cancelled(request),
        }
    }

    fn tick(&mut self) {
        while self.farewells.try_join_next().is_some() {}
        let now = Instant::now();
        if self.reception.as_ref().is_some_and(|r| now >= r.until) {
            self.reception = None;
            self.dirty = true;
        }
        if self.quarantine.is_some_and(|until| now >= until) {
            self.quarantine = None;
            self.dirty = true;
        }
        if now >= self.relist && self.listing.is_none() {
            self.relist = now + RELIST;
            self.list_networks();
        }
        self.dirty |= self.online.expire(now);
        self.check_typed();
        self.check_meeting();
        self.check_session();
    }

    /// Termina o que envolve outro computador.
    fn wind_down(&mut self) {
        if self.session.is_some() || self.meeting.is_some() {
            self.farewells.spawn_local(tokio::time::sleep(FLUSH));
        }
        if let Some(announcement) = self.reception.as_mut().and_then(Reception::hide) {
            self.farewells.spawn_local(announcement.stop());
        }
        self.search = None;
        self.confirm(false);
        self.stop_here();
        self.go_offline();
    }

    fn keep_settings(&mut self) {
        if let Err(error) = self.settings.save() {
            let text = format!("Não foi possível guardar as preferências: {error}.");
            self.problem(Failure::Other(text));
        }
    }
}

/// O que se vê e se mostra na rede.
impl Core {
    fn receive(&mut self, pairing: bool) {
        if self.session.is_some() {
            return;
        }
        let Some(interface) = self.network() else {
            return self.problem(Failure::NoNetwork);
        };
        self.notice = None;
        if self.reception.is_none() {
            match Reception::open(&interface, self.port, &self.me, &self.peers) {
                Ok(reception) => self.reception = Some(reception),
                Err(failure) => return self.problem(failure),
            }
        }
        if let Some(reception) = &mut self.reception {
            reception.renew(pairing);
        }
        self.announce();
    }

    /// Anuncia, ou refaz o anúncio. Sem ele a recepção continua valendo, e o outro lado digita o endereço.
    pub(crate) fn announce(&mut self) {
        if let Some(reception) = &mut self.reception
            && let Err(failure) = reception.announce(&self.settings.nickname)
        {
            self.problem(failure);
        }
    }

    fn start_search(&mut self) {
        let Some(interface) = self.network() else {
            return self.problem(Failure::NoNetwork);
        };
        match Search::start(&interface) {
            Ok(search) => self.search = Some(search),
            Err(failure) => self.problem(failure),
        }
    }

    fn restart_search(&mut self) {
        if self.search.take().is_some() {
            self.start_search();
        }
    }

    fn sighted(&mut self, sighting: Sighting) {
        let mine = |found: &str| self.reception.as_ref().is_some_and(|r| r.is_at(found));
        if matches!(&sighting, Sighting::Found(found) if mine(&found.instance)) {
            return;
        }
        let Some(search) = &mut self.search else {
            return;
        };
        self.dirty = true;
        let interface = search.interface().clone();
        let inside = self.inside.clone();
        search.note(sighting, |found| {
            let (instance, addresses) = (found.instance.clone(), found.addresses.clone());
            Task::spawn(async move {
                let who = lan::identify(interface, addresses).await;
                let _ = inside.send(Inside::Identified(Asked::Announced(instance), who));
            })
        });
    }

    /// Procura um endereço digitado.
    fn look(&mut self, address: SocketAddr) {
        let Some(interface) = self.network() else {
            return self.problem(Failure::NoNetwork);
        };
        self.notice = None;
        self.typed = Some(Typed::new(address, self.who_is_at(address, interface)));
    }

    /// Pergunta quem está em um endereço.
    fn who_is_at(&self, address: SocketAddr, interface: Interface) -> Task {
        let inside = self.inside.clone();
        Task::spawn(async move {
            let who = lan::identify(interface, vec![address]).await;
            let _ = inside.send(Inside::Identified(Asked::Typed(address), who));
        })
    }

    /// Um endereço digitado só continua na lista enquanto alguém recebe nele.
    fn check_typed(&mut self) {
        let due = self.typed.as_ref().filter(|t| t.is_due());
        if let Some(address) = due.map(Typed::address)
            && let Some(interface) = self.network()
        {
            let asking = self.who_is_at(address, interface);
            if let Some(typed) = &mut self.typed {
                typed.recheck(asking);
            }
        }
    }

    fn found_at(&mut self, address: SocketAddr, who: Result<PeerId, LanError>) {
        let Some(typed) = self.typed.as_mut().filter(|t| t.address() == address) else {
            return;
        };
        if who == Ok(self.me.id()) {
            self.typed = None;
            return self.problem(Failure::OwnAddress);
        }
        if !typed.answered(who) {
            self.typed = None;
        }
    }

    fn list_networks(&mut self) {
        let (list, inside) = (Arc::clone(&self.networks), self.inside.clone());
        self.listing = Some(Task::spawn(async move {
            if let Ok(found) = tokio::task::spawn_blocking(move || list()).await {
                let _ = inside.send(Inside::Networks(found));
            }
        }));
    }

    /// Para o que usava uma rede que sumiu ou trocou de endereço. Nada passa sozinho para outra.
    fn networks_are(&mut self, found: Vec<Interface>) {
        if found == self.interfaces {
            return;
        }
        self.interfaces = found;
        let gone = |interface: &Interface, used: Vec<_>| {
            !lan::still_there(interface, used, &self.interfaces)
        };
        let reception = self.reception.as_ref().is_some_and(|r| {
            let used = r.addresses().iter().map(SocketAddr::ip).collect();
            gone(r.interface(), used)
        });
        let search = self.search.as_ref().is_some_and(|s| {
            let current = self
                .interfaces
                .iter()
                .find(|i| i.name == s.interface().name);
            current.is_none_or(|i| i.subnets != s.interface().subnets)
        });
        let session = self.session.as_ref().is_some_and(|s| {
            // A conexão pela internet vigia as placas que usa.
            let Some(interface) = s.local() else {
                return false;
            };
            let used = match s.wire.as_ref().and_then(Wire::route) {
                Some((local, _)) => vec![local.ip()],
                None => interface.subnets.iter().map(|s| s.address).collect(),
            };
            gone(interface, used)
        });
        if search {
            self.restart_search();
        }
        if reception {
            self.reception = None;
            self.problem(Failure::NetworkGone);
        }
        if session {
            self.stop(Cause::LinkLost, Some(Failure::NetworkGone));
        }
    }

    fn rename_peer(&mut self, id: &PeerId, nickname: &str) {
        let (Some(mut peer), Some(nickname)) =
            (self.peers.get(id).cloned(), clean_nickname(nickname))
        else {
            return;
        };
        peer.nickname = nickname;
        if let Err(error) = self.peers.add(peer) {
            self.problem(error.into());
        }
    }

    fn forget(&mut self, id: &PeerId) {
        if self.session.as_ref().is_some_and(|s| s.is_with(id)) {
            self.stop(Cause::Revoked, None);
        }
        // Ao sair, retira do servidor a lista antiga. Uma sessão com outro
        // computador já está oculta e também sairá no fim.
        if self.online.started() && self.session.is_none() {
            self.go_offline();
        }
        if let Err(error) = self.peers.forget(id) {
            self.problem(error.into());
        }
        if let Some(reception) = &self.reception {
            reception.trust(&self.peers);
        }
    }
}

/// O que o sistema permite.
impl Core {
    /// Pergunta uma vez que imagens este computador comprime e abre. O sistema pode demorar a responder.
    fn list_formats(&self) {
        if let Some(studio) = self.studio.clone() {
            let inside = self.inside.clone();
            tokio::task::spawn_blocking(move || {
                let _ = inside.send(Inside::Formats(studio.encodes(), studio.decodes()));
            });
        }
    }

    /// Consulta o sistema em um processo à parte. Só um pedido explícito abre um diálogo dele.
    fn examine(&mut self, order: Order) {
        if self.doctor.is_none() {
            let Ok(worker) = Worker::start(&*self.launcher) else {
                return self.problem(Failure::NoAgent);
            };
            self.doctor = Some(Doctor {
                worker,
                unanswered: 0,
            });
        }
        if let Some(doctor) = &mut self.doctor {
            doctor.worker.send(order);
            doctor.unanswered += 1;
        }
    }

    fn examined(&mut self, event: Option<Event>) {
        let Some(doctor) = &mut self.doctor else {
            return;
        };
        match event {
            Some(Event::Capabilities(session, list)) => {
                self.abilities = Some(Abilities { session, list });
                doctor.unanswered -= 1;
                if doctor.unanswered == 0 {
                    self.doctor = None;
                }
            }
            Some(_) => {}
            None => {
                self.doctor = None;
                self.problem(Failure::NoAgent);
            }
        }
        self.dirty = true;
    }
}

async fn answer(doctor: &mut Option<Doctor>) -> Option<Event> {
    match doctor {
        Some(doctor) => doctor.worker.next().await,
        None => pending().await,
    }
}
