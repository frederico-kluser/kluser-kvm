//! O sinalizador de verdade, em loopback, atrás de uma réplica de porta de entrada TOTP.
//!
//! A réplica faz o que uma borda faz: pede um código, responde com cookie e desvio, conta tentativas e
//! responde no lugar do servidor quando algo não vai bem. O relógio dos códigos é do teste.

#![allow(dead_code)]

use std::collections::HashSet;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::header::{CONTENT_TYPE, COOKIE, DATE, LOCATION, SET_COOKIE};
use axum::http::{HeaderMap, Method};
use axum::response::Response;
use kkvm_identity::{Identity, PeerId};
use kkvm_online::{
    GateProfile, Incoming, Installation, KnownPeer, OnlineError, OpenEdge, ReasonCookie, Server,
    ServerProfile,
};
use kkvm_signal::files::Folder;
use kkvm_signal::relay::FakeRelay;
use kkvm_signal::service::{RelaySetup, Service, Settings};
use kkvm_signal::{Listener, serve};
use kkvm_signal_api::{MEDIA_TYPE, route};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

const FORM: &str = "/entrar";
const FIELD: &str = "codigo";
const PASS: &str = "porta";
const REASON: &str = "motivo";
const MAX_FAILURES: u32 = 5;

/// Derruba o teste se ele parar de avançar, para que uma espera sem fim apareça como falha. Conta o tempo
/// de verdade, porque os testes adiantam o do Tokio.
struct Watchdog(Sender<()>);

impl Watchdog {
    fn start() -> Self {
        let (alive, dropped) = channel();
        let test = std::thread::current().name().map(str::to_owned);
        std::thread::spawn(move || {
            let end = dropped.recv_timeout(Duration::from_secs(120));
            if end == Err(RecvTimeoutError::Timeout) {
                eprintln!("{test:?} não terminou em 2 min");
                std::process::exit(101);
            }
        });
        Self(alive)
    }
}

/// Como a borda está se comportando.
#[derive(Clone, Default)]
pub enum Mode {
    /// Pede o código e depois deixa passar.
    #[default]
    Gated,
    /// Responde sempre com este código, em texto.
    Broken(u16),
    /// Desvia para outro endereço.
    Elsewhere(String),
    /// Mostra o formulário como se fosse a página pedida.
    PlainForm,
    /// Um servidor mentiroso: responde isto a qualquer pedido, com o tipo de mídia do sinalizador.
    Forged(String),
}

/// Estado da borda, que o teste muda à vontade.
pub struct Gate {
    pub mode: Mode,
    /// Hora que a borda informa, se não for a certa.
    pub date: Option<String>,
    /// Perde a próxima resposta a este pedido, depois de o servidor já a ter dado, e então muda de
    /// comportamento.
    pub lose: Option<(Method, &'static str, Mode)>,
    /// Responde uma vez a este pedido no lugar do sinalizador, com este código e este corpo.
    pub once: Option<(Method, &'static str, u16, &'static str)>,
    /// Segura o próximo destes pedidos até alguém entrar no sinalizador depois dele.
    pub hold: Option<(Method, &'static str)>,
    /// Pedidos recebidos, sem o conteúdo.
    pub log: Vec<(Method, String)>,
    /// Caminhos dos pedidos a que o sinalizador já respondeu.
    answered: Vec<String>,
    upstream: u16,
    window: u64,
    last_used: Option<u64>,
    failures: u32,
    passes: HashSet<String>,
}

type Shared = Arc<Mutex<Gate>>;

pub fn code_at(window: u64) -> String {
    format!("{:06}", (window * 7919 + 104_729) % 1_000_000)
}

fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    let all = headers.get(COOKIE)?.to_str().ok()?.split("; ");
    all.filter_map(|pair| pair.split_once('='))
        .find(|(n, _)| *n == name)
        .map(|(_, value)| value.to_owned())
}

fn page(status: u16, kind: &str, text: &str) -> Response {
    let response = Response::builder()
        .status(status)
        .header(CONTENT_TYPE, kind);
    response.body(Body::from(text.to_owned())).unwrap()
}

fn back(cookie: &str) -> Response {
    let attributes = "Path=/; HttpOnly; SameSite=Strict; Secure";
    let response = Response::builder()
        .status(303)
        .header(LOCATION, "/")
        .header(SET_COOKIE, format!("{cookie}; {attributes}"));
    response.body(Body::empty()).unwrap()
}

impl Gate {
    /// O código de agora.
    pub fn code(&self) -> String {
        code_at(self.window)
    }

    /// O autenticador mostra o próximo.
    pub fn next_window(&mut self) -> String {
        self.window += 1;
        self.code()
    }

    /// Todos os cookies vencem.
    pub fn expire(&mut self) {
        self.passes.clear();
    }

    /// Pedidos recebidos em `path`.
    pub fn count(&self, path: &str) -> usize {
        self.log.iter().filter(|(_, p)| p == path).count()
    }

    /// Pedidos a `path` a que o sinalizador já respondeu.
    pub fn answered(&self, path: &str) -> usize {
        self.answered.iter().filter(|p| *p == path).count()
    }

    fn form(&mut self, body: &str) -> Response {
        let given = body.strip_prefix(&format!("{FIELD}=")).unwrap_or_default();
        let window = (self.window - 1..=self.window + 1).find(|w| code_at(*w) == given);
        let reused = window.is_some_and(|w| self.last_used.is_some_and(|last| w <= last));
        if self.failures >= MAX_FAILURES {
            return back(&format!("{REASON}=limite; Max-Age=30"));
        }
        match window {
            Some(window) if !reused => {
                self.last_used = Some(window);
                self.failures = 0;
                let pass = format!("passe{window}");
                self.passes.insert(pass.clone());
                back(&format!("{PASS}={pass}; Max-Age=43200"))
            }
            _ => {
                self.failures += 1;
                let why = if reused { "repetido" } else { "errado" };
                back(&format!("{REASON}={why}; Max-Age=30"))
            }
        }
    }

    /// Resposta da própria borda, ou nada, se o pedido puder passar.
    fn answer(
        &mut self,
        method: &Method,
        path: &str,
        headers: &HeaderMap,
        body: &str,
    ) -> Option<Response> {
        const HTML: &str = "text/html; charset=utf-8";
        match &self.mode {
            Mode::Gated => {}
            Mode::Broken(status) => return Some(page(*status, "text/plain", "borda")),
            Mode::PlainForm => return Some(page(200, HTML, "<form>código</form>")),
            Mode::Forged(json) => return Some(page(200, MEDIA_TYPE, json)),
            Mode::Elsewhere(to) => {
                let response = Response::builder().status(302).header(LOCATION, to);
                return Some(response.body(Body::empty()).unwrap());
            }
        }
        if cookie(headers, PASS).is_some_and(|pass| self.passes.contains(&pass)) {
            let same = |(m, p, ..): &mut (Method, &str, u16, &str)| m == method && *p == path;
            let (.., status, body) = self.once.take_if(same)?;
            return Some(page(status, MEDIA_TYPE, body));
        }
        Some(if method == Method::POST && path == FORM {
            self.form(body)
        } else if self.failures >= MAX_FAILURES {
            page(403, "text/plain", "muitas tentativas")
        } else if method == Method::GET {
            page(401, HTML, "<form>código</form>")
        } else {
            page(401, "text/plain", "código necessário")
        })
    }
}

async fn attend(
    State((gate, http)): State<(Shared, reqwest::Client)>,
    request: Request,
) -> Response {
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, 1 << 20).await else {
        return page(400, "text/plain", "pedido incompleto");
    };
    let path = parts.uri.path().to_owned();
    let (upstream, date, held) = {
        let mut gate = gate.lock().unwrap();
        gate.log.push((parts.method.clone(), path.clone()));
        let text = String::from_utf8_lossy(&body);
        if let Some(mut response) = gate.answer(&parts.method, &path, &parts.headers, &text) {
            if let Some(date) = &gate.date {
                response.headers_mut().insert(DATE, date.parse().unwrap());
            }
            return response;
        }
        let same = |(m, p): &mut (Method, &str)| *m == parts.method && *p == path;
        let held = gate.hold.take_if(same).map(|_| gate.answered(route::LOGIN));
        (gate.upstream, gate.date.clone(), held)
    };
    if let Some(before) = held {
        while gate.lock().unwrap().answered(route::LOGIN) == before {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
    let target = parts.uri.path_and_query().unwrap();
    let mut request = http
        .request(
            parts.method.clone(),
            format!("http://127.0.0.1:{upstream}{target}"),
        )
        .body(body);
    for (name, value) in &parts.headers {
        if name != "host" && name != "content-length" {
            request = request.header(name, value);
        }
    }
    let Ok(answer) = request.send().await else {
        return page(502, "text/plain", "sinalizador desligado");
    };
    let mut response = Response::builder().status(answer.status());
    for (name, value) in answer.headers() {
        if name != "transfer-encoding" && name != "content-length" {
            response = response.header(name, value);
        }
    }
    if let Some(date) = date {
        response = response.header(DATE, date);
    }
    let Ok(body) = answer.bytes().await else {
        return page(502, "text/plain", "sinalizador desligado");
    };
    let mut gate = gate.lock().unwrap();
    let same = |(m, p, _): &mut (Method, &str, Mode)| *m == parts.method && *p == path;
    if let Some((.., then)) = gate.lose.take_if(same) {
        gate.mode = then;
        return page(502, "text/plain", "resposta perdida");
    }
    gate.answered.push(path);
    response.body(Body::from(body)).unwrap()
}

pub fn gate_profile() -> GateProfile {
    GateProfile {
        path: FORM.into(),
        field: FIELD.into(),
        reason: Some(ReasonCookie {
            cookie: REASON.into(),
            reused: "repetido".into(),
            limited: "limite".into(),
        }),
    }
}

pub struct World {
    gate: Shared,
    pub port: u16,
    pub relay: FakeRelay,
    pub folder: Folder,
    _path: TempDir,
    signaler: Mutex<JoinHandle<()>>,
    pub a: Arc<Identity>,
    pub b: Arc<Identity>,
    /// Registrado, mas sem permissão com ninguém.
    pub c: Arc<Identity>,
    _watchdog: Watchdog,
}

impl World {
    pub async fn start() -> Self {
        let [a, b, c] = [1, 2, 3].map(|seed| Arc::new(Identity::from_seed(&[seed; 32])));
        let path = tempfile::tempdir().unwrap();
        let folder = Folder::open(path.path()).unwrap();
        let ids = [(a.id(), "Um"), (b.id(), "Dois"), (c.id(), "Três")];
        folder
            .edit(|registry| {
                for (id, name) in ids {
                    registry.register(id, name)?;
                }
                registry.allow(ids[0].0, ids[1].0)
            })
            .unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let relay = FakeRelay::default();
        let (upstream, signaler) = signaler(port, &folder, &relay).await;
        let gate = Arc::new(Mutex::new(Gate {
            mode: Mode::Gated,
            date: None,
            lose: None,
            once: None,
            hold: None,
            log: Vec::new(),
            answered: Vec::new(),
            upstream,
            window: 1000,
            last_used: None,
            failures: 0,
            passes: HashSet::new(),
        }));
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        let app = Router::new()
            .fallback(attend)
            .with_state((gate.clone(), http));
        tokio::spawn(async move { axum::serve(listener, app).await });
        Self {
            gate,
            port,
            relay,
            folder,
            _path: path,
            signaler: Mutex::new(signaler),
            a,
            b,
            c,
            _watchdog: Watchdog::start(),
        }
    }

    pub fn gate(&self) -> MutexGuard<'_, Gate> {
        self.gate.lock().unwrap()
    }

    /// O sinalizador termina e outro começa, com o mesmo registro e nada mais.
    pub async fn restart(&self) {
        self.signaler.lock().unwrap().abort();
        let (upstream, task) = signaler(self.port, &self.folder, &self.relay).await;
        *self.signaler.lock().unwrap() = task;
        self.gate().upstream = upstream;
    }

    /// Um computador com o servidor configurado e a borda ainda fechada.
    pub fn server(&self) -> Server {
        let profile = ServerProfile::loopback(self.port, Some(gate_profile())).unwrap();
        Server::new(profile).unwrap()
    }

    /// Passa pela borda, com um código que ninguém usou.
    pub async fn open(&self, server: &Server) -> OpenEdge {
        let code = self.gate().next_window();
        server.enter(&code).await.unwrap()
    }

    pub async fn join(&self, me: &Arc<Identity>) -> Installation {
        let edge = self.open(&self.server()).await;
        edge.authenticate(me.clone()).await.unwrap()
    }

    /// A e B entram e se aceitam. B abre a visibilidade, e A o encontra.
    pub async fn meet(&self) -> (Installation, Installation, KnownPeer) {
        let (a, b) = (self.join(&self.a).await, self.join(&self.b).await);
        a.announce(&[self.b.id()], false).await.unwrap();
        assert!(b.announce(&[self.a.id()], true).await.unwrap().is_some());
        let peers = a.peers().await.unwrap();
        assert_eq!(ids(&peers), [self.b.id()]);
        (a, b, peers[0])
    }
}

/// Um sinalizador novo, e a porta dele. `edge` é a porta que os computadores usam.
async fn signaler(edge: u16, folder: &Folder, relay: &FakeRelay) -> (u16, JoinHandle<()>) {
    let service = Service::new(Settings {
        origin: format!("http://127.0.0.1:{edge}"),
        folder: folder.clone(),
        stun: vec!["stun:stun.example.com:3478".into()],
        relay: Some(RelaySetup {
            provider: Arc::new(relay.clone()),
            per_month: 100,
            per_day: 100,
        }),
    })
    .unwrap();
    let listener = Listener::bind(0).await.unwrap();
    let port = listener.port().unwrap();
    let task = tokio::spawn(serve(listener, service, std::future::pending()));
    (port, task)
}

pub fn ids(peers: &[KnownPeer]) -> Vec<PeerId> {
    peers.iter().map(KnownPeer::id).collect()
}

/// Adianta o relógio de todos os prazos, deste programa e do servidor. A rede continua de verdade.
pub async fn jump(time: Duration) {
    tokio::time::pause();
    tokio::time::advance(time).await;
    tokio::time::resume();
}

/// O instante de agora no relógio que [`jump`] adianta.
pub fn clock() -> Instant {
    tokio::time::Instant::now().into_std()
}

/// Adianta o relógio aos poucos, até a operação terminar.
pub async fn hurry<T>(operation: impl Future<Output = T>) -> T {
    let mut operation = std::pin::pin!(operation);
    loop {
        jump(Duration::from_secs(1)).await;
        let step = Duration::from_millis(20);
        if let Ok(result) = tokio::time::timeout(step, operation.as_mut()).await {
            return result;
        }
    }
}

/// Próximo envelope, atravessando falhas passageiras.
pub async fn receive(here: &Installation) -> Incoming {
    loop {
        match here.next().await {
            Ok(message) => return message,
            Err(error) if error.is_temporary() => {}
            Err(error) => panic!("{error}"),
        }
    }
}

/// Espera o sinalizador responder a um pedido a `path`.
pub async fn answered(w: &World, path: &str) {
    while w.gate().answered(path) == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Se nada chega durante um tempo.
pub async fn silent(here: &Installation) -> bool {
    tokio::time::timeout(Duration::from_millis(700), here.next())
        .await
        .is_err()
}

/// Começa algo e desiste em seguida, antes da resposta. Um prazo de zero não garante isso: o relógio anda de
/// milissegundo em milissegundo, e uma resposta local cabe em um deles.
pub async fn abandon(started: impl Future) {
    tokio::select! {
        biased;
        _ = started => panic!("a resposta não podia estar pronta"),
        () = async {} => {}
    }
}

pub fn failed<T>(result: Result<T, OnlineError>) -> OnlineError {
    match result {
        Ok(_) => panic!("devia ter falhado"),
        Err(error) => error,
    }
}
