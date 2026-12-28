//! Desktop simulado: um barramento D-Bus só do teste, o portal e a conversa dele com o compositor.
//!
//! O portal cobra a ordem e as regras que o de verdade cobra: barreiras só na borda externa, sempre
//! do arranjo atual de monitores, e nada de ligar a captura antes de abrir o fluxo.

use std::collections::HashMap;
use std::fmt::Debug;
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use ashpd::PortalError;
use futures_util::StreamExt;
use kkvm_platform::Platform;
use kkvm_platform_linux::detect::Environment;
use tokio::runtime::Runtime;
use zbus::connection::Builder;
use zbus::fdo::DBusProxy;
use zbus::message::Header;
use zbus::names::OwnedUniqueName;
use zbus::wire::{DynamicType, ObjectPath, OwnedFd, OwnedObjectPath, OwnedVariant, Variant};
use zbus::{Connection, interface};

use super::compositor::{Did, Kind, Region, Stream, serve};
use super::{PATIENCE, missing};

const NAME: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const SHELL: &str = "/org/gnome/Shell";

pub const CAPTURE: &str = "InputCapture";
pub const REMOTE: &str = "RemoteDesktop";
pub const SHORTCUTS: &str = "GlobalShortcuts";

/// Teclado e ponteiro, na numeração dos portais.
pub const BOTH: u32 = 3;

/// Extremos de uma barreira.
pub type Line = (i32, i32, i32, i32);

type Options = HashMap<String, OwnedVariant>;
type Results<'a> = HashMap<&'a str, Variant<'a>>;

/// Barramento que só este teste usa.
pub struct Bus {
    child: Child,
    pub address: String,
}

impl Bus {
    pub fn start() -> Option<Self> {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let config = std::env::temp_dir().join(format!("kkvm-{}-{count}.conf", std::process::id()));
        std::fs::write(
            &config,
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=/tmp</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*"/>
    <allow receive_sender="*"/>
    <allow own="*"/>
  </policy>
</busconfig>"#,
        )
        .unwrap();
        let spawned = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--nopidfile", "--nosyslog", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn();
        let mut child = match spawned {
            Ok(child) => child,
            Err(_) => {
                missing("dbus-daemon");
                return None;
            }
        };
        let mut address = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        let _ = std::fs::remove_file(config);
        assert!(!address.is_empty(), "o barramento não subiu");
        Some(Self {
            child,
            address: address.trim().to_owned(),
        })
    }

    /// Queda abrupta.
    pub fn kill(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
    }

    /// Para o barramento sem fechá-lo, como em um sistema travado, até descartar a guarda.
    pub fn freeze(&self) -> Frozen {
        let process = self.child.id();
        assert!(signal("-STOP", process));
        Frozen(process)
    }
}

/// Barramento parado.
pub struct Frozen(u32);

impl Drop for Frozen {
    fn drop(&mut self) {
        signal("-CONT", self.0);
    }
}

fn signal(name: &str, process: u32) -> bool {
    let mut kill = Command::new("kill");
    let sent = kill.args([name, &process.to_string()]).status();
    sent.is_ok_and(|status| status.success())
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// O que a pessoa responde no diálogo do sistema.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// Concede estes dispositivos.
    Grant(u32),
    Refuse,
    /// Deixa o diálogo aberto.
    Silence,
}

/// Como este desktop se comporta. O padrão funciona inteiro.
#[derive(Clone)]
pub struct Script {
    /// Versão de cada portal, ou `None` quando o desktop não o tem.
    pub capture: Option<u32>,
    pub remote: Option<u32>,
    pub sources: Option<u32>,
    pub shortcuts: Option<u32>,
    /// Versão do GNOME por trás do portal. Vazia quando ele não a diz, e `None` em outro desktop.
    pub gnome: Option<&'static str>,
    /// Dispositivos anunciados.
    pub offered: u32,
    pub answer: Answer,
    /// Largura, altura e canto de cada monitor.
    pub zones: Vec<(u32, u32, i32, i32)>,
    /// Barreiras que o compositor recusa por conta própria.
    pub refuses: fn(Line) -> bool,
    /// Se o desktop por trás do portal sabe entregar o fluxo a quem aplica entrada.
    pub eis: bool,
    /// Dispositivos que o fluxo entrega.
    pub kinds: Vec<Kind>,
    pub regions: Vec<Region>,
    /// Tecla que ficou no atalho, como o sistema a descreve.
    pub trigger: &'static str,
    /// Responde fora do protocolo.
    pub broken: bool,
    /// Liga a captura e nunca responde a quem pediu.
    pub mute: bool,
}

impl Default for Script {
    fn default() -> Self {
        Self {
            capture: Some(2),
            remote: Some(2),
            sources: Some(1),
            shortcuts: Some(1),
            gnome: None,
            offered: BOTH,
            answer: Answer::Grant(BOTH),
            zones: vec![(1_920, 1_080, 0, 0)],
            refuses: |_| false,
            eis: true,
            kinds: vec![Kind::Pointer, Kind::Keyboard, Kind::Absolute],
            regions: vec![(0, 0, 1_920, 1_080, 1.0)],
            trigger: "F8",
            broken: false,
            mute: false,
        }
    }
}

/// O que o portal recebeu.
#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    /// Sessão nova.
    Session,
    /// Dispositivos pedidos.
    Asked(u32),
    Barriers(Vec<Line>),
    Enabled,
    /// `Release`, com o número da ativação.
    Released(Option<u32>),
    Disabled,
    /// Atalho pedido, com a tecla sugerida.
    Shortcut(String),
    /// A sessão foi fechada em ordem.
    Closed,
    /// O programa saiu do barramento.
    Left,
}

/// Lista do que aconteceu, na ordem, com o instante de cada item.
pub struct Ledger<T>(Receiver<(Instant, T)>);

impl<T: Debug + PartialEq> Ledger<T> {
    /// Tudo até `last`, inclusive, e quando `last` aconteceu.
    pub fn until(&self, last: &T) -> (Vec<T>, Instant) {
        let deadline = Instant::now() + PATIENCE;
        let mut seen = Vec::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let Ok((at, what)) = self.0.recv_timeout(left) else {
                panic!("{last:?} não chegou; antes veio {seen:?}");
            };
            let done = what == *last;
            seen.push(what);
            if done {
                return (seen, at);
            }
        }
    }

    pub fn next(&self) -> T {
        let next = self.0.recv_timeout(PATIENCE);
        next.expect("mais nada aconteceu").1
    }

    pub fn rest(&self) -> Vec<T> {
        self.0.try_iter().map(|(_, what)| what).collect()
    }
}

pub struct Desktop {
    pub heard: Ledger<Heard>,
    pub did: Ledger<Did>,
    streams: Receiver<Stream>,
    portal: Connection,
    desk: Arc<Desk>,
    pub runtime: Runtime,
    pub bus: Bus,
}

/// O que as interfaces do portal compartilham.
struct Desk {
    script: Script,
    heard: Sender<(Instant, Heard)>,
    did: Sender<(Instant, Did)>,
    streams: Sender<Stream>,
    clients: Mutex<Vec<Client>>,
}

/// Quem abriu uma sessão.
#[derive(Clone)]
struct Client {
    name: OwnedUniqueName,
    /// Portal que ele usa.
    portal: &'static str,
    session: OwnedObjectPath,
    /// Já pediu o fluxo EIS.
    streaming: bool,
}

impl Desktop {
    pub fn start(script: Script) -> Option<Self> {
        let bus = Bus::start()?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let (heard, all_heard) = channel();
        let (did, all_did) = channel();
        let (streams, all_streams) = channel();
        let desk = Arc::new(Desk {
            script,
            heard,
            did,
            streams,
            clients: Mutex::default(),
        });
        let portal = runtime.block_on(open(&bus.address, &desk)).unwrap();
        Some(Self {
            heard: Ledger(all_heard),
            did: Ledger(all_did),
            streams: all_streams,
            portal,
            desk,
            runtime,
            bus,
        })
    }

    pub fn environment(&self) -> Environment {
        Environment {
            session_type: Some("wayland".into()),
            session_bus: Some(self.bus.address.clone()),
            ..Environment::default()
        }
    }

    pub fn platform(&self) -> Box<dyn Platform> {
        kkvm_platform_linux::open(self.environment())
    }

    pub fn script(&self) -> &Script {
        &self.desk.script
    }

    /// Fluxo EIS do cliente que acabou de se ligar.
    pub fn stream(&self) -> Stream {
        let stream = self.streams.recv_timeout(PATIENCE);
        stream.expect("ninguém se ligou ao compositor")
    }

    /// Espera a captura ficar armada e devolve o fluxo dela.
    pub fn armed(&self) -> Stream {
        self.heard.until(&Heard::Enabled);
        self.stream()
    }

    /// Manda um sinal do portal `portal` ao último cliente dele. `body` recebe a sessão do cliente.
    pub fn signal<B: serde::Serialize + DynamicType>(
        &self,
        portal: &str,
        member: &str,
        body: impl FnOnce(OwnedObjectPath) -> B,
    ) {
        let client = self.desk.client(portal);
        let interface = format!("org.freedesktop.portal.{portal}");
        self.send(
            &client.name,
            PATH,
            &interface,
            member,
            &body(client.session),
        );
    }

    /// Sinal da captura, com ou sem número de ativação.
    pub fn tell(&self, member: &str, id: Option<u32>) {
        let mut details = Results::new();
        if let Some(id) = id {
            details.insert("activation_id", id.into());
        }
        self.signal(CAPTURE, member, |session| (session, details));
    }

    /// Aperta ou solta o atalho global de quem o pediu.
    pub fn shortcut(&self, down: bool) {
        let member = if down { "Activated" } else { "Deactivated" };
        self.signal(SHORTCUTS, member, |session| {
            (session, "parar", 0u64, Results::new())
        });
    }

    /// O sistema encerra a última sessão aberta.
    pub fn close_session(&self) {
        let client = self.desk.clients.lock().unwrap().last().unwrap().clone();
        let interface = "org.freedesktop.portal.Session";
        let body = (Results::new(),);
        self.send(&client.name, &client.session, interface, "Closed", &body);
    }

    fn send(
        &self,
        to: &OwnedUniqueName,
        path: &str,
        interface: &str,
        member: &str,
        body: &(impl serde::Serialize + DynamicType),
    ) {
        let sent = self
            .portal
            .emit_signal(Some(to), path, interface, member, body);
        self.runtime.block_on(sent).unwrap();
    }

    /// O processo do portal cai.
    pub fn crash(&self) {
        let _ = self.runtime.block_on(self.portal.clone().close());
    }
}

async fn open(address: &str, desk: &Arc<Desk>) -> zbus::Result<Connection> {
    let mut builder = Builder::address(address);
    if desk.script.capture.is_some() {
        builder = builder.serve_at(PATH, Capture(Arc::clone(desk)));
    }
    if desk.script.remote.is_some() {
        builder = builder.serve_at(PATH, Remote(Arc::clone(desk)));
    }
    if let Some(sources) = desk.script.sources {
        builder = builder.serve_at(PATH, ScreenCast(sources));
    }
    if desk.script.shortcuts.is_some() {
        builder = builder.serve_at(PATH, Shortcuts(Arc::clone(desk)));
    }
    if let Some(version) = desk.script.gnome {
        builder = builder.name("org.gnome.Mutter.InputCapture");
        if !version.is_empty() {
            let shell = Shell(version);
            builder = builder.name("org.gnome.Shell").serve_at(SHELL, shell);
        }
    }
    let portal = builder.build().await?;
    let names = DBusProxy::new(&portal).await?;
    let mut owners = names.receive_name_owner_changed().await?;
    let watching = Arc::clone(desk);
    tokio::spawn(async move {
        while let Some(change) = owners.next().await {
            let args = change.args().unwrap();
            let known = {
                let clients = watching.clients.lock().unwrap();
                let mut names = clients.iter().map(|client| client.name.as_str());
                names.any(|name| name == args.name().as_str())
            };
            if known && args.new_owner().is_none() {
                watching.hear(Heard::Left);
            }
        }
    });
    portal.request_name(NAME).await?;
    Ok(portal)
}

impl Desk {
    fn hear(&self, what: Heard) {
        let _ = self.heard.send((Instant::now(), what));
    }

    /// Caminho que o cliente já espera, a partir do nome dele e do token que mandou.
    fn handle(header: &Header<'_>, options: &Options, kind: &str) -> OwnedObjectPath {
        let sender = header.sender().unwrap().as_str();
        let sender = sender.trim_start_matches(':').replace('.', "_");
        let key = if kind == "session" {
            "session_handle_token"
        } else {
            "handle_token"
        };
        let Some(Variant::Str(token)) = options.get(key).map(|value| &**value) else {
            panic!("pedido sem {key}");
        };
        let path = format!("{PATH}/{kind}/{sender}/{}", token.as_str());
        ObjectPath::try_from(path).unwrap().into()
    }

    /// Último cliente de um portal.
    fn client(&self, portal: &str) -> Client {
        let clients = self.clients.lock().unwrap();
        let mut last = clients.iter().rev();
        let client = last.find(|client| client.portal == portal);
        client.expect("ninguém abriu sessão").clone()
    }

    async fn create(
        self: &Arc<Self>,
        portal: &'static str,
        bus: &Connection,
        header: &Header<'_>,
        options: &Options,
    ) -> OwnedObjectPath {
        let session = Self::handle(header, options, "session");
        self.clients.lock().unwrap().push(Client {
            name: header.sender().unwrap().to_owned().into(),
            portal,
            session: session.clone(),
            streaming: false,
        });
        let closer = Session(Arc::clone(self));
        bus.object_server().at(&session, closer).await.unwrap();
        self.hear(Heard::Session);
        if self.script.broken {
            return ObjectPath::try_from("/caminho/errado").unwrap().into();
        }
        session
    }

    /// Responde a um pedido, se a pessoa respondeu.
    async fn answer(
        &self,
        bus: &Connection,
        header: &Header<'_>,
        options: &Options,
        code: u32,
        results: Results<'_>,
    ) -> Result<OwnedObjectPath, PortalError> {
        let request = Self::handle(header, options, "request");
        bus.emit_signal(
            header.sender(),
            &request,
            "org.freedesktop.portal.Request",
            "Response",
            &(code, results),
        )
        .await?;
        Ok(request)
    }

    /// Responde a um pedido que abre um diálogo. `grant` monta o que é concedido.
    async fn decide(
        &self,
        bus: &Connection,
        header: &Header<'_>,
        options: &Options,
        grant: impl FnOnce(u32) -> Results<'static>,
    ) -> Result<OwnedObjectPath, PortalError> {
        match self.script.answer {
            Answer::Grant(devices) => self.answer(bus, header, options, 0, grant(devices)).await,
            Answer::Refuse => self.answer(bus, header, options, 1, Results::new()).await,
            Answer::Silence => Ok(Self::handle(header, options, "request")),
        }
    }

    /// Recusa o que o portal de verdade recusa antes de o fluxo existir.
    fn streaming(&self) -> Result<(), PortalError> {
        if self.client(CAPTURE).streaming {
            return Ok(());
        }
        Err(PortalError::Failed("o fluxo ainda não foi aberto".into()))
    }

    fn connect(&self) -> OwnedFd {
        let (near, far) = UnixStream::pair().unwrap();
        let (kinds, regions) = (self.script.kinds.clone(), self.script.regions.clone());
        let (streams, did) = (self.streams.clone(), self.did.clone());
        std::thread::spawn(move || serve(near, kinds, regions, streams, did));
        self.clients.lock().unwrap().last_mut().unwrap().streaming = true;
        std::os::fd::OwnedFd::from(far).into()
    }

    /// Se a barreira está inteira na borda externa de um monitor.
    fn outer(&self, (x1, y1, x2, y2): Line) -> bool {
        let zones = &self.script.zones;
        let spans = |zone: &(u32, u32, i32, i32)| {
            let (_, height, _, top) = *zone;
            y1 >= top && y2 < top + height as i32 && y1 < y2
        };
        let touches = |zone: &(u32, u32, i32, i32)| {
            let (_, height, left, top) = *zone;
            left == x1 && y1 < top + height as i32 && y2 >= top
        };
        x1 == x2
            && zones
                .iter()
                .any(|zone| zone.2 + zone.0 as i32 == x1 && spans(zone))
            && !zones.iter().any(touches)
    }
}

fn number(options: &Options, key: &str) -> Option<u32> {
    match options.get(key).map(|value| &**value) {
        Some(Variant::U32(number)) => Some(*number),
        _ => None,
    }
}

struct Shell(&'static str);

#[interface(name = "org.gnome.Shell")]
impl Shell {
    #[zbus(property)]
    async fn shell_version(&self) -> &str {
        self.0
    }
}

struct Session(Arc<Desk>);

#[interface(name = "org.freedesktop.portal.Session")]
impl Session {
    async fn close(&self) {
        self.0.hear(Heard::Closed);
    }
}

struct Capture(Arc<Desk>);

/// Número do arranjo de monitores, que cada pedido de barreiras precisa repetir.
const ZONE_SET: u32 = 41;

#[interface(name = "org.freedesktop.portal.InputCapture", spawn = false)]
impl Capture {
    #[zbus(property, name = "version")]
    async fn version(&self) -> u32 {
        self.0.script.capture.unwrap()
    }

    #[zbus(property)]
    async fn supported_capabilities(&self) -> u32 {
        self.0.script.offered
    }

    async fn create_session(
        &self,
        _parent: &str,
        options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<OwnedObjectPath, PortalError> {
        assert_eq!(
            self.0.script.capture,
            Some(1),
            "a versão 2 tem outro caminho"
        );
        let session = self.0.create(CAPTURE, bus, &header, &options).await;
        self.0
            .hear(Heard::Asked(number(&options, "capabilities").unwrap()));
        self.0
            .decide(bus, &header, &options, |granted| {
                Results::from([
                    ("session_handle", session.into_inner().into()),
                    ("capabilities", granted.into()),
                ])
            })
            .await
    }

    async fn create_session2(
        &self,
        options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Results<'static> {
        assert!(self.0.script.capture >= Some(2));
        let session = self.0.create(CAPTURE, bus, &header, &options).await;
        Results::from([("session_handle", session.into_inner().into())])
    }

    async fn start(
        &self,
        _session: ObjectPath<'_>,
        _parent: &str,
        options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<OwnedObjectPath, PortalError> {
        self.0
            .hear(Heard::Asked(number(&options, "capabilities").unwrap()));
        self.0
            .decide(bus, &header, &options, |granted| {
                Results::from([("capabilities", granted.into())])
            })
            .await
    }

    async fn get_zones(
        &self,
        _session: ObjectPath<'_>,
        options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<OwnedObjectPath, PortalError> {
        let results = Results::from([
            ("zones", self.0.script.zones.clone().into()),
            ("zone_set", ZONE_SET.into()),
        ]);
        self.0.answer(bus, &header, &options, 0, results).await
    }

    async fn set_pointer_barriers(
        &self,
        _session: ObjectPath<'_>,
        options: Options,
        barriers: Vec<Options>,
        zone_set: u32,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<OwnedObjectPath, PortalError> {
        if zone_set != ZONE_SET {
            return Err(PortalError::InvalidArgument("arranjo antigo".into()));
        }
        let mut failed = Vec::new();
        let mut placed = Vec::new();
        for barrier in &barriers {
            let id = number(barrier, "barrier_id").unwrap();
            let position = barrier["position"].clone();
            let line = Line::try_from(position).unwrap();
            if !self.0.outer(line) || (self.0.script.refuses)(line) {
                failed.push(id);
            }
            placed.push(line);
        }
        self.0.hear(Heard::Barriers(placed));
        let results = Results::from([("failed_barriers", failed.into())]);
        self.0.answer(bus, &header, &options, 0, results).await
    }

    async fn enable(&self, _session: ObjectPath<'_>, _options: Options) -> Result<(), PortalError> {
        self.0.streaming()?;
        self.0.hear(Heard::Enabled);
        if self.0.script.mute {
            std::future::pending::<()>().await;
        }
        Ok(())
    }

    async fn disable(
        &self,
        _session: ObjectPath<'_>,
        _options: Options,
    ) -> Result<(), PortalError> {
        self.0.streaming()?;
        self.0.hear(Heard::Disabled);
        Ok(())
    }

    async fn release(&self, _session: ObjectPath<'_>, options: Options) -> Result<(), PortalError> {
        self.0.streaming()?;
        self.0
            .hear(Heard::Released(number(&options, "activation_id")));
        Ok(())
    }

    #[zbus(name = "ConnectToEIS")]
    async fn connect_to_eis(&self, _session: ObjectPath<'_>, _options: Options) -> OwnedFd {
        self.0.connect()
    }
}

struct ScreenCast(u32);

#[interface(name = "org.freedesktop.portal.ScreenCast", spawn = false)]
impl ScreenCast {
    #[zbus(property, name = "version")]
    async fn version(&self) -> u32 {
        4
    }

    #[zbus(property)]
    async fn available_source_types(&self) -> u32 {
        self.0
    }
}

struct Remote(Arc<Desk>);

#[interface(name = "org.freedesktop.portal.RemoteDesktop", spawn = false)]
impl Remote {
    #[zbus(property, name = "version")]
    async fn version(&self) -> u32 {
        self.0.script.remote.unwrap()
    }

    #[zbus(property)]
    async fn available_device_types(&self) -> u32 {
        self.0.script.offered
    }

    async fn create_session(
        &self,
        options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<OwnedObjectPath, PortalError> {
        let session = self.0.create(REMOTE, bus, &header, &options).await;
        // Este portal manda o caminho como texto, e assim ficou por compatibilidade.
        let session = Variant::from(session.as_str().to_owned());
        let results = Results::from([("session_handle", session)]);
        self.0.answer(bus, &header, &options, 0, results).await
    }

    async fn select_devices(
        &self,
        _session: ObjectPath<'_>,
        options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<OwnedObjectPath, PortalError> {
        self.0
            .hear(Heard::Asked(number(&options, "types").unwrap()));
        assert!(
            number(&options, "persist_mode").unwrap_or(0) == 0
                && !options.contains_key("restore_token"),
            "a permissão vale só para este uso"
        );
        self.0
            .answer(bus, &header, &options, 0, Results::new())
            .await
    }

    async fn start(
        &self,
        _session: ObjectPath<'_>,
        _parent: &str,
        options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<OwnedObjectPath, PortalError> {
        self.0
            .decide(bus, &header, &options, |granted| {
                Results::from([("devices", granted.into())])
            })
            .await
    }

    #[zbus(name = "ConnectToEIS")]
    async fn connect_to_eis(
        &self,
        _session: ObjectPath<'_>,
        _options: Options,
    ) -> Result<OwnedFd, zbus::fdo::Error> {
        if self.0.script.eis {
            Ok(self.0.connect())
        } else {
            Err(zbus::fdo::Error::UnknownMethod("ConnectToEIS".into()))
        }
    }
}

struct Shortcuts(Arc<Desk>);

#[interface(name = "org.freedesktop.portal.GlobalShortcuts", spawn = false)]
impl Shortcuts {
    #[zbus(property, name = "version")]
    async fn version(&self) -> u32 {
        self.0.script.shortcuts.unwrap()
    }

    async fn create_session(
        &self,
        options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<OwnedObjectPath, PortalError> {
        if self.0.script.offered == 0 {
            return Err(PortalError::NotAllowed("An app id is required".into()));
        }
        let session = self.0.create(SHORTCUTS, bus, &header, &options).await;
        let session = Variant::from(session.as_str().to_owned());
        let results = Results::from([("session_handle", session)]);
        self.0.answer(bus, &header, &options, 0, results).await
    }

    async fn bind_shortcuts(
        &self,
        _session: ObjectPath<'_>,
        shortcuts: Vec<(String, Options)>,
        _parent: &str,
        options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<OwnedObjectPath, PortalError> {
        let [(id, wanted)] = &shortcuts[..] else {
            panic!("um atalho só: {shortcuts:?}");
        };
        let Variant::Str(preferred) = &*wanted["preferred_trigger"] else {
            panic!("sem tecla sugerida");
        };
        self.0.hear(Heard::Shortcut(preferred.as_str().to_owned()));
        let bound = shortcut(id, self.0.script.trigger);
        self.0
            .decide(bus, &header, &options, |_| {
                Results::from([("shortcuts", bound.into())])
            })
            .await
    }
}

/// Um atalho como o portal o descreve.
pub fn shortcut(id: &str, trigger: &str) -> Vec<(String, HashMap<String, Variant<'static>>)> {
    let text = |text: &str| Variant::from(text.to_owned());
    let details = HashMap::from([
        ("description".to_owned(), text("Parar de ser controlado")),
        ("trigger_description".to_owned(), text(trigger)),
    ]);
    vec![(id.to_owned(), details)]
}
