//! Sinalizador em memória e pedidos feitos direto às rotas, sem rede.

#![allow(dead_code)]

use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderMap, Method, Request};
use data_encoding::HEXLOWER;
use kkvm_identity::envelope::seal;
use kkvm_identity::{Identity, PeerId};
use kkvm_signal::files::Folder;
use kkvm_signal::relay::FakeRelay;
use kkvm_signal::service::{RelaySetup, Service, Settings};
use kkvm_signal_api::{
    Access, Blob, Challenge, Login, LoginRequest, MEDIA_TYPE, Outgoing, Presence, Problem, Refusal,
    VERSION, route,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tempfile::TempDir;
use tower::ServiceExt;

pub const ORIGIN: &str = "https://kvm.example.com";
pub const S: [u8; 16] = [7; 16];

pub fn login(me: &Identity, origin: &str, challenge: &[u8]) -> Vec<u8> {
    let login = Login {
        version: VERSION,
        origin: origin.into(),
        challenge: challenge.to_vec(),
    };
    seal(me, &login)
}

/// Resposta já conferida: toda ela traz o tipo de mídia do sinalizador e proíbe guardar.
#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn json<T: DeserializeOwned>(&self) -> T {
        assert_eq!(self.status, 200, "{}", String::from_utf8_lossy(&self.body));
        serde_json::from_slice(&self.body).unwrap()
    }

    pub fn refusal(&self) -> Refusal {
        let problem: Problem = serde_json::from_slice(&self.body).unwrap();
        assert_eq!(self.status, problem.error.status());
        problem.error
    }
}

pub struct World {
    pub service: Arc<Service>,
    pub relay: FakeRelay,
    pub folder: Folder,
    pub path: TempDir,
    app: Router,
    pub a: Identity,
    pub b: Identity,
    /// Registrado, mas sem permissão com ninguém.
    pub c: Identity,
}

impl World {
    pub fn new() -> Self {
        let [a, b, c] = [1, 2, 3].map(|seed| Identity::from_seed(&[seed; 32]));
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
        let relay = FakeRelay::default();
        let service = Service::new(Settings {
            origin: ORIGIN.into(),
            folder: folder.clone(),
            stun: vec!["stun:stun.example.com:3478".into()],
            relay: Some(RelaySetup {
                provider: Arc::new(relay.clone()),
                per_month: 100,
                per_day: 100,
            }),
        })
        .unwrap();
        let app = kkvm_signal::http::router(service.clone());
        Self {
            service,
            relay,
            folder,
            path,
            app,
            a,
            b,
            c,
        }
    }

    pub async fn send(&self, request: Request<Body>) -> Reply {
        let response = self.app.clone().oneshot(request).await.unwrap();
        let (parts, body) = response.into_parts();
        let body = to_bytes(body, 1 << 20).await.unwrap().to_vec();
        assert_eq!(parts.headers[CONTENT_TYPE], MEDIA_TYPE);
        assert_eq!(parts.headers[CACHE_CONTROL], "no-store");
        Reply {
            status: parts.status.as_u16(),
            headers: parts.headers,
            body,
        }
    }

    /// Pedido bem formado, com ou sem acesso.
    pub fn request(method: Method, path: &str, token: Option<&str>, body: Body) -> Request<Body> {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(CONTENT_TYPE, MEDIA_TYPE);
        if let Some(token) = token {
            request = request.header(AUTHORIZATION, format!("Bearer {token}"));
        }
        request.body(body).unwrap()
    }

    pub async fn call(
        &self,
        method: Method,
        path: &str,
        token: &str,
        body: &impl Serialize,
    ) -> Reply {
        let body = serde_json::to_vec(body).unwrap();
        self.send(Self::request(method, path, Some(token), body.into()))
            .await
    }

    pub async fn get(&self, path: &str, token: &str) -> Reply {
        self.send(Self::request(Method::GET, path, Some(token), Body::empty()))
            .await
    }

    pub async fn enter(&self, me: &Identity) -> String {
        let request = Self::request(Method::POST, route::CHALLENGE, None, Body::empty());
        let Challenge { challenge } = self.send(request).await.json();
        let body = LoginRequest {
            envelope: Blob(login(me, ORIGIN, &challenge.0)),
        };
        let access: Access = self
            .call(Method::POST, route::LOGIN, "", &body)
            .await
            .json();
        access.token
    }

    pub async fn announce(&self, token: &str, accepts: &[PeerId], visible: bool) {
        let accepts = accepts.to_vec();
        let body = Presence { accepts, visible };
        let reply = self.call(Method::PUT, route::PRESENCE, token, &body).await;
        assert_eq!(reply.status, 200);
    }

    /// A e B entram, aceitam um ao outro, e B abre a visibilidade.
    pub async fn meet(&self) -> (String, String) {
        let (a, b) = (self.enter(&self.a).await, self.enter(&self.b).await);
        self.announce(&a, &[self.b.id()], false).await;
        self.announce(&b, &[self.a.id()], true).await;
        (a, b)
    }

    pub async fn post(&self, me: &Identity, token: &str, to: PeerId, sequence: u32) -> Reply {
        let envelope = Blob(login(me, &format!("mensagem {sequence}"), &[]));
        let session = S;
        let body = Outgoing {
            session,
            to,
            sequence,
            envelope,
        };
        self.call(Method::POST, route::MESSAGES, token, &body).await
    }

    /// A convida e B responde.
    pub async fn negotiate(&self) -> (String, String) {
        let (a, b) = self.meet().await;
        assert_eq!(self.post(&self.a, &a, self.b.id(), 1).await.status, 200);
        assert_eq!(self.post(&self.b, &b, self.a.id(), 1).await.status, 200);
        (a, b)
    }
}

pub fn session_body() -> serde_json::Value {
    serde_json::json!({ "session": HEXLOWER.encode(&S) })
}
