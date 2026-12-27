use std::error::Error;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use kkvm_identity::Identity;
use kkvm_identity::envelope::seal;
use kkvm_signal_api::{
    Access, Blob, Challenge, Login, LoginRequest, MAX_BATCH, MAX_ENVELOPE, MEDIA_TYPE, Problem,
    Refusal, VERSION, route,
};
use reqwest::header::{ACCEPT, CONTENT_TYPE, COOKIE, DATE, LOCATION, SET_COOKIE};
use reqwest::{Client, Method, RequestBuilder, Response};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::time::Instant;

use crate::edge::explain;
use crate::error::{ClockSkew, OnlineError};
use crate::installation::Installation;
use crate::jar::Jar;
use crate::lock;
use crate::profile::ServerProfile;
use crate::work::{Work, persist};

/// Tempo para conectar, com o TLS.
const CONNECT: Duration = Duration::from_secs(5);
/// Tempo para uma resposta que não depende de espera.
pub const ANSWER: Duration = Duration::from_secs(10);
/// Por quanto tempo repetir o que a pessoa está esperando na tela.
pub const PATIENCE: Duration = Duration::from_secs(5);
/// Maior resposta aceita: um lote de envelopes em base64 e folga.
const MAX_ANSWER: usize = MAX_BATCH * MAX_ENVELOPE * 4 / 3 + 8 * 1024;
/// Maior desafio que se aceita assinar.
const MAX_CHALLENGE: usize = 64;

/// Um servidor configurado, sem nada provado. Os cookies da borda ficam só aqui, em memória, e somem
/// com ele.
pub struct Server(Arc<Line>);

/// A borda deixou passar. Isto não identifica ninguém: falta provar quem é esta instalação.
pub struct OpenEdge(Arc<Line>);

impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Server").field(&self.0.profile).finish()
    }
}

impl std::fmt::Debug for OpenEdge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("OpenEdge").field(&self.0.profile).finish()
    }
}

impl Server {
    /// Prepara o contato com um servidor. Nada é enviado ainda.
    pub fn new(profile: ServerProfile) -> Result<Self, OnlineError> {
        let secure = profile.origin.starts_with("https://");
        let http = Client::builder()
            .https_only(secure)
            // Seguir um desvio levaria o pedido a um lugar que a pessoa não escolheu.
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT)
            .user_agent("kluser-kvm");
        let http = if secure { http } else { http.no_proxy() };
        Ok(Self(Arc::new(Line {
            http: http.build().map_err(|_| OnlineError::Certificate)?,
            profile,
            jar: Mutex::default(),
            skew: Mutex::default(),
            busy: AtomicBool::new(false),
        })))
    }

    /// Vê se a borda deixa passar. [`OnlineError::CodeNeeded`] quer dizer que ela pede um código.
    pub async fn knock(&self) -> Result<OpenEdge, OnlineError> {
        let line = self.0.clone();
        let knock = async move { persist(Instant::now() + PATIENCE, || line.challenge()).await };
        match Work::start(knock).done().await {
            Ok(_) => Ok(OpenEdge(self.0.clone())),
            Err(OnlineError::CodeNeeded) if !self.0.profile.has_gate() => {
                Err(OnlineError::GateUnknown)
            }
            Err(error) => Err(error),
        }
    }

    /// Entrega à borda o código que a pessoa acabou de digitar.
    ///
    /// O código não é guardado nem reenviado: cada um só vale uma vez. Cancelar esta chamada não o
    /// desperdiça. Se ele já tiver saído, [`Server::knock`] encontra a borda aberta.
    ///
    /// Só funciona no modo local. Com uma [`Installation`] ativa, a resposta é
    /// [`OnlineError::StillOnline`], porque uma tecla digitada poderia estar indo para o outro computador.
    pub async fn enter(&self, code: &str) -> Result<OpenEdge, OnlineError> {
        if !self.0.profile.has_gate() {
            return Err(OnlineError::GateUnknown);
        }
        if self.0.busy.load(SeqCst) {
            return Err(OnlineError::StillOnline);
        }
        let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
        if !(6..=8).contains(&code.len()) || !code.bytes().all(|b| b.is_ascii_digit()) {
            return Err(OnlineError::CodeMalformed);
        }
        let line = self.0.clone();
        // Fora de `Work`, para terminar mesmo que ninguém espere.
        let submitted = tokio::spawn(async move { line.submit(&code).await });
        match submitted.await {
            Ok(result) => result.map(|()| OpenEdge(self.0.clone())),
            Err(failure) => std::panic::resume_unwind(failure.into_panic()),
        }
    }

    /// Diferença entre o relógio deste computador e o do servidor, medida na última resposta, se for grande
    /// o bastante para atrapalhar um código ou um convite.
    pub fn clock_skew(&self) -> Option<ClockSkew> {
        *lock(&self.0.skew)
    }
}

impl OpenEdge {
    /// Prova ao sinalizador que esta instalação tem a chave dela.
    ///
    /// Só pode haver uma [`Installation`] por [`Server`]. Se outro programa entrar com a mesma identidade,
    /// o acesso daqui acaba: vale sempre o último.
    pub async fn authenticate(&self, me: Arc<Identity>) -> Result<Installation, OnlineError> {
        let seat = Seat::take(&self.0).ok_or(OnlineError::StillOnline)?;
        let (line, key) = (self.0.clone(), me.clone());
        let login = async move { persist(Instant::now() + PATIENCE, || line.login(&key)).await };
        let access = Work::start(login).done().await?;
        Ok(Installation::new(seat, me, access))
    }
}

/// Lugar da única instalação ativa de um servidor. Enquanto está ocupado, ninguém digita código.
pub struct Seat(Arc<Line>);

impl Seat {
    fn take(line: &Arc<Line>) -> Option<Self> {
        let free = !line.busy.swap(true, SeqCst);
        free.then(|| Self(line.clone()))
    }

    pub fn line(&self) -> Arc<Line> {
        self.0.clone()
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        self.0.busy.store(false, SeqCst);
    }
}

/// Pedido ao sinalizador.
#[derive(Clone)]
pub struct Ask {
    method: Method,
    path: String,
    body: Option<Vec<u8>>,
    patience: Duration,
}

impl Ask {
    pub fn get(path: impl Into<String>) -> Self {
        Self {
            method: Method::GET,
            path: path.into(),
            body: None,
            patience: ANSWER,
        }
    }

    pub fn post(path: &str, body: &impl Serialize) -> Self {
        Self {
            method: Method::POST,
            // Os tipos do contrato sempre viram JSON.
            body: Some(serde_json::to_vec(body).unwrap_or_default()),
            ..Self::get(path)
        }
    }

    pub fn put(path: &str, body: &impl Serialize) -> Self {
        Self {
            method: Method::PUT,
            ..Self::post(path, body)
        }
    }

    /// Para o que o servidor segura por mais tempo antes de responder.
    pub fn patient(self, longer: Duration) -> Self {
        Self {
            patience: self.patience + longer,
            ..self
        }
    }
}

/// O caminho até um servidor. Só faz pedidos à origem do perfil.
pub struct Line {
    profile: ServerProfile,
    http: Client,
    jar: Mutex<Jar>,
    skew: Mutex<Option<ClockSkew>>,
    /// Há uma instalação ativa.
    busy: AtomicBool,
}

impl Line {
    /// Pergunta ao sinalizador. `Ok(Err(_))` é uma recusa dele. `Err(_)` veio da borda, da rede ou de
    /// uma resposta que não faz sentido.
    pub async fn ask<T: DeserializeOwned>(
        &self,
        ask: Ask,
        token: Option<&str>,
    ) -> Result<Result<T, Problem>, OnlineError> {
        let mut request = self
            .http
            .request(ask.method, format!("{}{}", self.profile.origin, ask.path))
            .timeout(ask.patience)
            .header(ACCEPT, MEDIA_TYPE);
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        if let Some(body) = ask.body {
            request = request.header(CONTENT_TYPE, MEDIA_TYPE).body(body);
        }
        let response = self.exchange(request).await?;
        if !is_ours(&response) {
            return Err(self.explain(&response));
        }
        let success = response.status().is_success();
        let body = read(response).await?;
        let parsed = if success {
            serde_json::from_slice(&body).map(Ok)
        } else {
            serde_json::from_slice(&body).map(Err)
        };
        parsed.map_err(|_| OnlineError::Protocol)
    }

    async fn challenge(&self) -> Result<Vec<u8>, OnlineError> {
        let ask = Ask {
            method: Method::POST,
            ..Ask::get(route::CHALLENGE)
        };
        let Challenge { challenge } = self.ask(ask, None).await??;
        if challenge.0.len() > MAX_CHALLENGE {
            return Err(OnlineError::Protocol);
        }
        Ok(challenge.0)
    }

    /// Entra com a chave desta instalação.
    pub async fn login(&self, me: &Identity) -> Result<Access, OnlineError> {
        for _ in 0..2 {
            let login = Login {
                version: VERSION,
                origin: self.profile.origin.clone(),
                challenge: self.challenge().await?,
            };
            let request = LoginRequest {
                envelope: Blob(seal(me, &login)),
            };
            match self.ask(Ask::post(route::LOGIN, &request), None).await? {
                // O desafio venceu no caminho. Vale tentar com outro.
                Err(problem) if problem.error == Refusal::BadChallenge => {}
                answer => return Ok(answer?),
            }
        }
        Err(OnlineError::Protocol)
    }

    /// Envia o formulário da borda e confere se ela passou a deixar passar.
    async fn submit(&self, code: &str) -> Result<(), OnlineError> {
        let gate = self.profile.gate.as_ref();
        let gate = gate.ok_or(OnlineError::GateUnknown)?;
        if let Some(reason) = &gate.reason {
            lock(&self.jar).take(&reason.cookie);
        }
        let request = self
            .http
            .post(format!("{}{}", self.profile.origin, gate.path))
            .timeout(ANSWER)
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(format!("{}={code}", gate.field));
        let response = self.exchange(request).await?;
        if let Some(reason) = &gate.reason {
            let said = lock(&self.jar).take(&reason.cookie);
            match said {
                Some(value) if value == reason.reused => return Err(OnlineError::CodeReused),
                Some(value) if value == reason.limited => return Err(OnlineError::TooManyCodes),
                Some(_) => return Err(self.rejected()),
                None => {}
            }
        }
        // Uma resposta do sinalizador mostra que a borda já estava aberta. As outras, inclusive o
        // desvio depois do formulário, não dizem se o código valeu: quem diz é a próxima pergunta.
        if !is_ours(&response) {
            match self.explain(&response) {
                OnlineError::CodeNeeded => {}
                error => return Err(error),
            }
        }
        match persist(Instant::now() + PATIENCE, || self.challenge()).await {
            Ok(_) => Ok(()),
            Err(OnlineError::CodeNeeded) => Err(self.rejected()),
            Err(error) => Err(error),
        }
    }

    fn rejected(&self) -> OnlineError {
        OnlineError::CodeRejected(*lock(&self.skew))
    }

    /// Faz um pedido com os cookies do perfil, guarda os que vierem e anota o relógio do servidor.
    async fn exchange(&self, mut request: RequestBuilder) -> Result<Response, OnlineError> {
        if let Some(cookies) = lock(&self.jar).header() {
            request = request.header(COOKIE, cookies);
        }
        let response = request.send().await.map_err(|e| unreachable(&e))?;
        let now = SystemTime::now();
        let text = |value: &reqwest::header::HeaderValue| value.to_str().ok().map(str::to_owned);
        for cookie in response.headers().get_all(SET_COOKIE) {
            if let Some(cookie) = text(cookie) {
                lock(&self.jar).store(&cookie, now);
            }
        }
        let date = response.headers().get(DATE).and_then(text);
        if let Some(there) = date.and_then(|date| httpdate::parse_http_date(&date).ok()) {
            let seconds = |at: SystemTime| at.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
            *lock(&self.skew) = ClockSkew::noticeable(seconds(now), seconds(there));
        }
        Ok(response)
    }

    fn explain(&self, response: &Response) -> OnlineError {
        let location = response.headers().get(LOCATION);
        explain(
            response.status().as_u16(),
            location.and_then(|to| to.to_str().ok()),
            &self.profile.origin,
            self.profile.has_gate(),
        )
    }
}

/// Se quem respondeu foi o sinalizador, e não a borda.
fn is_ours(response: &Response) -> bool {
    let kind = response.headers().get(CONTENT_TYPE);
    kind.and_then(|kind| kind.to_str().ok()?.split(';').next())
        .is_some_and(|kind| kind.trim().eq_ignore_ascii_case(MEDIA_TYPE))
}

async fn read(mut response: Response) -> Result<Vec<u8>, OnlineError> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| unreachable(&e))? {
        if body.len() + chunk.len() > MAX_ANSWER {
            return Err(OnlineError::Protocol);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// Uma falha de TLS precisa de outra providência que não a de falta de rede.
fn unreachable(error: &reqwest::Error) -> OnlineError {
    let mut next: Option<&(dyn Error + 'static)> = Some(error);
    while let Some(error) = next {
        if error.is::<rustls::Error>() {
            return OnlineError::Certificate;
        }
        // O `source` de um `io::Error` pula o erro que ele embrulha.
        next = match error
            .downcast_ref::<io::Error>()
            .and_then(io::Error::get_ref)
        {
            Some(inner) => Some(inner),
            None => error.source(),
        };
    }
    OnlineError::Unreachable
}
