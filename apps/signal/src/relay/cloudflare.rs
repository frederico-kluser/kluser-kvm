//! Cloudflare Realtime TURN.
//!
//! <https://developers.cloudflare.com/realtime/turn/generate-credentials/>

use std::time::Duration;

use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue};
use reqwest::{Client, StatusCode, Url};
use serde::Deserialize;
use zeroize::Zeroizing;

use super::{Credential, KeyError, Pending, RelayFailure, RelayProvider, ServiceKey};

const BASE: &str = "https://rtc.live.cloudflare.com/";
/// Prazo de cada pedido. Quem negocia tem 30 s, e a rota direta não espera por isto.
const TIMEOUT: Duration = Duration::from_secs(5);
const MAX_ANSWER: usize = 16 * 1024;

/// Provedor da Cloudflare, com uma chave TURN criada no painel.
#[derive(Debug)]
pub struct Cloudflare {
    http: Client,
    key_url: Url,
    key: ServiceKey,
}

#[derive(Deserialize)]
struct Answer {
    #[serde(rename = "iceServers")]
    ice_servers: Vec<IceServer>,
}

#[derive(Deserialize)]
struct IceServer {
    urls: Vec<String>,
    username: Option<String>,
    credential: Option<String>,
}

impl Cloudflare {
    /// Provedor para a chave TURN `key_id`. Confere a chave de serviço agora, para que um engano de
    /// configuração apareça ao iniciar.
    pub fn new(key_id: &str, key: ServiceKey) -> Result<Self, KeyError> {
        Self::at(BASE, key_id, key)
    }

    /// O mesmo, em outro endereço. Só os testes usam.
    #[doc(hidden)]
    pub fn at(base: &str, key_id: &str, key: ServiceKey) -> Result<Self, KeyError> {
        key.read()?;
        let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-';
        if key_id.is_empty() || key_id.len() > 128 || !key_id.bytes().all(plain) {
            return Err(KeyError::Malformed);
        }
        let key_url = Url::parse(base)
            .and_then(|base| base.join(&format!("v1/turn/keys/{key_id}/credentials/")))
            .map_err(|_| KeyError::Malformed)?;
        let http = Client::builder()
            .https_only(base == BASE)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(TIMEOUT)
            .build()
            .map_err(|_| KeyError::Unreadable)?;
        Ok(Self { http, key_url, key })
    }

    /// Faz um pedido e devolve o corpo, se o código for o esperado.
    fn call(
        &self,
        path: &[&str],
        body: Option<String>,
        expected: StatusCode,
    ) -> Pending<Result<Vec<u8>, RelayFailure>> {
        let http = self.http.clone();
        let mut url = self.key_url.clone();
        if let Ok(mut segments) = url.path_segments_mut() {
            segments.pop_if_empty().extend(path);
        }
        let key = self.key.read().map_err(|_| RelayFailure::Key);
        Box::pin(async move {
            let bearer = Zeroizing::new(format!("Bearer {}", *key?));
            let mut bearer = HeaderValue::from_str(&bearer).map_err(|_| RelayFailure::Key)?;
            bearer.set_sensitive(true);
            let mut request = http.post(url).header(AUTHORIZATION, bearer);
            if let Some(body) = body {
                request = request.header(CONTENT_TYPE, "application/json").body(body);
            }
            let mut response = request
                .send()
                .await
                .map_err(|_| RelayFailure::Unavailable)?;
            match response.status() {
                status if status == expected => {}
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::NOT_FOUND => {
                    return Err(RelayFailure::Key);
                }
                _ => return Err(RelayFailure::Unavailable),
            }
            let mut answer = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|_| RelayFailure::Unavailable)?
            {
                if answer.len() + chunk.len() > MAX_ANSWER {
                    return Err(RelayFailure::Unavailable);
                }
                answer.extend_from_slice(&chunk);
            }
            Ok(answer)
        })
    }
}

impl RelayProvider for Cloudflare {
    fn issue(&self, lifetime: Duration) -> Pending<Result<Credential, RelayFailure>> {
        let body = format!(r#"{{"ttl":{}}}"#, lifetime.as_secs());
        let answer = self.call(&["generate-ice-servers"], Some(body), StatusCode::CREATED);
        Box::pin(async move { read(&answer.await?).ok_or(RelayFailure::Unavailable) })
    }

    fn revoke(&self, username: &str) -> Pending<Result<(), RelayFailure>> {
        let answer = self.call(&[username, "revoke"], None, StatusCode::NO_CONTENT);
        Box::pin(async move { answer.await.map(drop) })
    }
}

/// Extrai a credencial. O que não tiver a forma esperada é descartado aqui, e não chega ao cliente.
fn read(answer: &[u8]) -> Option<Credential> {
    let answer: Answer = serde_json::from_slice(answer).ok()?;
    let (urls, username, password) = answer
        .ice_servers
        .into_iter()
        .find_map(|s| Some((s.urls, s.username?, s.credential?)))?;
    let clean =
        |text: &str| (1..=512).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_graphic());
    let relay =
        |url: &String| clean(url) && (url.starts_with("turn:") || url.starts_with("turns:"));
    let urls: Vec<_> = urls.into_iter().filter(relay).take(16).collect();
    (!urls.is_empty() && clean(&username) && clean(&password)).then_some(Credential {
        urls,
        username,
        password,
    })
}
