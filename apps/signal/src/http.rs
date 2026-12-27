//! Rotas. Cada uma confere o acesso antes de ler o corpo, e nenhuma olha cabeçalho de encaminhamento:
//! quem está na borda não decide quem é quem, e o endereço de origem não interessa.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE, RETRY_AFTER};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::{get, post, put};
use data_encoding::BASE64URL_NOPAD;
use kkvm_identity::PeerId;
use kkvm_signal_api::{
    ACCESS_LIFETIME, Access, Blob, Challenge, Done, InSession, Inbox, LoginRequest, MAX_BODY,
    MAX_WAIT, MEDIA_TYPE, Outgoing, Peers, Presence, Problem, Refusal, Visibility, millis, route,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::time::timeout;

use crate::counters::Count;
use crate::service::Service;

/// Tempo para um corpo pequeno chegar inteiro.
const BODY_TIMEOUT: Duration = Duration::from_secs(10);

type Shared = State<Arc<Service>>;

/// Todas as rotas. Não existe rota para entrada, imagem nem cadastro.
pub fn router(service: Arc<Service>) -> Router {
    Router::new()
        .route(route::CHALLENGE, post(challenge))
        .route(route::LOGIN, post(login))
        .route(route::PRESENCE, put(presence))
        .route(route::PEERS, get(peers))
        .route(route::MESSAGES, post(send).get(receive))
        .route(route::LEASE, post(lease))
        .route(route::RELAY, post(relay))
        .route(route::END, post(end))
        .fallback(unknown_route)
        .method_not_allowed_fallback(wrong_method)
        .with_state(service)
}

async fn unknown_route(State(service): Shared) -> Response {
    answer::<Done>(&service, Err(Refusal::UnknownRoute.into()))
}

async fn wrong_method(State(service): Shared) -> Response {
    answer::<Done>(&service, Err(Refusal::WrongMethod.into()))
}

fn answer<T: Serialize>(service: &Service, result: Result<T, Problem>) -> Response {
    service.counters.add(match &result {
        Ok(_) => Count::Served,
        Err(problem) if problem.error == Refusal::TooMany => Count::Limited,
        Err(_) => Count::Refused,
    });
    let (status, body, wait) = match &result {
        Ok(content) => (200, serde_json::to_vec(content), None),
        Err(problem) => (
            problem.error.status(),
            serde_json::to_vec(problem),
            problem.retry_after_ms,
        ),
    };
    let mut response = Response::new(Body::from(body.unwrap_or_default()));
    *response.status_mut() =
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let headers = response.headers_mut();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(MEDIA_TYPE));
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Some(wait) = wait {
        headers.insert(RETRY_AFTER, wait.div_ceil(1000).into());
    }
    response
}

/// Quem está falando, pelo acesso apresentado.
fn caller(service: &Service, headers: &HeaderMap) -> Result<PeerId, Problem> {
    let access = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok()?.strip_prefix("Bearer "))
        .and_then(|text| BASE64URL_NOPAD.decode(text.as_bytes()).ok())
        .ok_or(Refusal::Unauthenticated)?;
    service.hub(|hub, now| hub.caller(&access, now))
}

async fn read<T: DeserializeOwned>(request: Request) -> Result<T, Problem> {
    let kind = request.headers().get(CONTENT_TYPE);
    // Um navegador não consegue mandar este tipo a outra origem sem pedir licença antes, e aqui
    // ninguém responde a esse pedido.
    if kind.is_none_or(|kind| kind != MEDIA_TYPE) {
        return Err(Refusal::WrongMediaType.into());
    }
    let body = timeout(BODY_TIMEOUT, to_bytes(request.into_body(), MAX_BODY)).await;
    let body = body
        .map_err(|_| Refusal::Malformed)?
        .map_err(|_| Refusal::TooLarge)?;
    Ok(serde_json::from_slice(&body).map_err(|_| Refusal::Malformed)?)
}

/// Identifica quem fala e só depois lê o corpo.
async fn identified<T: DeserializeOwned>(
    service: &Service,
    request: Request,
) -> Result<(PeerId, T), Problem> {
    let me = caller(service, request.headers())?;
    Ok((me, read(request).await?))
}

async fn challenge(State(service): Shared) -> Response {
    let result = service.hub(|hub, now| hub.challenge(now));
    let blob = |bytes: [u8; 32]| Challenge {
        challenge: Blob(bytes.to_vec()),
    };
    answer(&service, result.map(blob))
}

async fn login(State(service): Shared, request: Request) -> Response {
    let result = async {
        let LoginRequest { envelope } = read(request).await?;
        let (access, now) = service.hub(|hub, now| (hub.login(&envelope.0, now), now));
        Ok(Access {
            token: BASE64URL_NOPAD.encode(&access?),
            valid_for_ms: millis(ACCESS_LIFETIME),
            instance: service.instance,
            unix_time: now.unix,
        })
    };
    let result = result.await;
    service.counters.add(match result {
        Ok(_) => Count::LoginAccepted,
        Err(_) => Count::LoginRefused,
    });
    answer(&service, result)
}

async fn presence(State(service): Shared, request: Request) -> Response {
    let result = async {
        let (me, Presence { accepts, visible }) = identified(&service, request).await?;
        let lasts = service.hub(|hub, now| hub.announce(&me, &accepts, visible, now))?;
        service.wake();
        Ok(Visibility {
            visible_for_ms: millis(lasts),
        })
    };
    answer(&service, result.await)
}

async fn peers(State(service): Shared, headers: HeaderMap) -> Response {
    let me = caller(&service, &headers);
    let peers = me.map(|me| Peers {
        peers: service.hub(|hub, now| hub.peers(&me, now)),
    });
    answer(&service, peers)
}

async fn send(State(service): Shared, request: Request) -> Response {
    let result = async {
        let (me, message) = identified::<Outgoing>(&service, request).await?;
        service.hub(|hub, now| hub.post(&me, message, now))?;
        service.counters.add(Count::Posted);
        service.wake();
        Ok(Done {})
    };
    answer(&service, result.await)
}

async fn receive(State(service): Shared, request: Request) -> Response {
    let result = async {
        let me = caller(&service, request.headers())?;
        let (after, wait) = poll_options(request.uri().query())?;
        let poll = service.hub(|hub, _| hub.begin_poll(&me))?;
        service.wake();
        let found = service.wait_for(wait, |hub, now| {
            hub.fetch(&me, poll, after, now).transpose()
        });
        let messages = found.await?.unwrap_or_default();
        Ok(Inbox { messages })
    };
    answer(&service, result.await)
}

/// `after`: último cursor recebido. `wait_ms`: quanto esperar se não houver nada.
fn poll_options(query: Option<&str>) -> Result<(u64, Duration), Problem> {
    let (mut after, mut wait) = (0, 0);
    for option in query
        .unwrap_or_default()
        .split('&')
        .filter(|o| !o.is_empty())
    {
        let (name, value) = option.split_once('=').ok_or(Refusal::Malformed)?;
        let value = value.parse().map_err(|_| Refusal::Malformed)?;
        match name {
            "after" => after = value,
            "wait_ms" => wait = value,
            _ => return Err(Refusal::Malformed.into()),
        }
    }
    Ok((after, Duration::from_millis(wait).min(MAX_WAIT)))
}

async fn lease(State(service): Shared, request: Request) -> Response {
    let result = async {
        let (me, InSession { session }) = identified(&service, request).await?;
        let lease = service.hub(|hub, now| hub.renew(&me, &session, now))?;
        service.counters.add(Count::Renewed);
        Ok(lease)
    };
    answer(&service, result.await)
}

async fn relay(State(service): Shared, request: Request) -> Response {
    let result = async {
        let (me, InSession { session }) = identified(&service, request).await?;
        service.servers(me, session).await
    };
    answer(&service, result.await)
}

async fn end(State(service): Shared, request: Request) -> Response {
    let result = async {
        let (me, InSession { session }) = identified(&service, request).await?;
        service.hub(|hub, now| hub.end(&me, &session, now))?;
        Ok(Done {})
    };
    answer(&service, result.await)
}
