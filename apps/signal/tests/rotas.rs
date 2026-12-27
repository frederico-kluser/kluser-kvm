//! Rotas, formatos e esperas, chamando o roteador direto e com o relógio parado pelo teste.

mod comum;

use std::convert::Infallible;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE, RETRY_AFTER};
use axum::http::{Method, Request};
use comum::{S, World, login, session_body};
use hyper::body::Frame;
use kkvm_signal::relay::Mode;
use kkvm_signal_api::{
    Blob, Challenge, Inbox, Lease, LoginRequest, MAX_BODY, MAX_ENVELOPE, MEDIA_TYPE, Outgoing,
    Peers, Presence, RELAY_LIFETIME, Refusal, RelayStatus, Servers, route,
};
use tokio::time::Instant;

const ROUTES: [(&str, &[Method]); 8] = [
    (route::CHALLENGE, &[Method::POST]),
    (route::LOGIN, &[Method::POST]),
    (route::PRESENCE, &[Method::PUT]),
    (route::PEERS, &[Method::GET]),
    (route::MESSAGES, &[Method::GET, Method::POST]),
    (route::LEASE, &[Method::POST]),
    (route::RELAY, &[Method::POST]),
    (route::END, &[Method::POST]),
];

#[tokio::test]
async fn so_existem_as_rotas_do_contrato() {
    let w = World::new();
    let methods = [
        Method::GET,
        Method::POST,
        Method::PUT,
        Method::DELETE,
        Method::PATCH,
        Method::OPTIONS,
    ];
    for (path, allowed) in ROUTES {
        for method in methods.clone() {
            let request = World::request(method.clone(), path, None, Body::empty());
            let refused = w.send(request).await;
            let known = refused.status != 405;
            assert_eq!(known, allowed.contains(&method), "{method} {path}");
        }
    }
    for path in [
        "/",
        "/v1",
        "/v1/input",
        "/v1/video",
        "/v1/media",
        "/v1/register",
        "/v1/installations",
        "/v1/sessions",
        "/v2/login",
        "/ws",
        "/metrics",
    ] {
        for method in methods.clone() {
            let request = World::request(method, path, None, Body::empty());
            assert_eq!(
                w.send(request).await.refusal(),
                Refusal::UnknownRoute,
                "{path}"
            );
        }
    }
}

#[tokio::test]
async fn sem_acesso_nada_responde_e_a_borda_nao_vale_como_prova() {
    let w = World::new();
    let (a, _) = w.meet().await;
    let protected = [
        (Method::PUT, route::PRESENCE),
        (Method::GET, route::PEERS),
        (Method::GET, route::MESSAGES),
        (Method::POST, route::MESSAGES),
        (Method::POST, route::LEASE),
        (Method::POST, route::RELAY),
        (Method::POST, route::END),
    ];
    let wrong = [
        None,
        Some(String::new()),
        Some("Bearer".into()),
        Some("Bearer ".into()),
        Some("Bearer !!!".into()),
        Some(format!("bearer {a}")),
        Some(format!("Basic {a}")),
        Some(format!("Bearer {a}A")),
    ];
    for (method, path) in protected {
        for value in &wrong {
            let mut request = Request::builder()
                .method(method.clone())
                .uri(path)
                .header(CONTENT_TYPE, MEDIA_TYPE)
                // O que uma borda ou um proxy costumam acrescentar.
                .header("x-forwarded-for", "127.0.0.1")
                .header("x-forwarded-user", "administrador")
                .header("forwarded", "for=127.0.0.1;proto=https")
                .header("cookie", format!("sessao={a}"));
            if let Some(value) = value {
                request = request.header(AUTHORIZATION, value);
            }
            // O corpo não importa: a recusa vem antes de lê-lo.
            let reply = w.send(request.body("lixo".into()).unwrap()).await;
            assert_eq!(
                reply.refusal(),
                Refusal::Unauthenticated,
                "{path} {value:?}"
            );
        }
    }
}

#[tokio::test]
async fn corpo_errado_e_recusado_sem_ser_repetido() {
    let w = World::new();
    let (a, _) = w.meet().await;
    let post = |path, body: Vec<u8>| World::request(Method::POST, path, Some(&a), body.into());
    let huge = vec![b' '; MAX_BODY + 1];
    assert_eq!(
        w.send(post(route::LEASE, huge)).await.refusal(),
        Refusal::TooLarge
    );

    let session = session_body().to_string();
    for body in [
        "",
        "null",
        "{}",
        r#"{"session":"segredo-1234"}"#,
        r#"{"session":"07070707070707070707070707070707ff"}"#,
        r#"{"session":"0707070707070707070707070707070X"}"#,
        &session.replace('}', r#","extra":1}"#),
        &session[..20],
    ] {
        let reply = w.send(post(route::LEASE, body.into())).await;
        assert_eq!(reply.refusal(), Refusal::Malformed, "{body}");
        assert_eq!(reply.body, br#"{"error":"malformed"}"#);
    }

    let mut plain = post(route::LEASE, session.into());
    plain
        .headers_mut()
        .insert(CONTENT_TYPE, "text/plain".parse().unwrap());
    assert_eq!(w.send(plain).await.refusal(), Refusal::WrongMediaType);
}

/// Corpo que nunca acaba de chegar.
struct Endless;

impl hyper::body::Body for Endless {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        Poll::Pending
    }
}

#[tokio::test(start_paused = true)]
async fn corpo_que_nao_chega_nao_segura_o_pedido() {
    let w = World::new();
    let start = Instant::now();
    let request = World::request(Method::POST, route::LOGIN, None, Body::new(Endless));
    assert_eq!(w.send(request).await.refusal(), Refusal::Malformed);
    assert_eq!(start.elapsed(), Duration::from_secs(10));
}

#[tokio::test]
async fn maior_envelope_cabe_no_corpo() {
    let w = World::new();
    let (a, b) = w.meet().await;
    // Enche o envelope até o limite exato.
    let empty = login(&w.a, "", &[]).len();
    let mut size = MAX_ENVELOPE - empty;
    while login(&w.a, "", &vec![0; size]).len() > MAX_ENVELOPE {
        size -= 1;
    }
    let envelope = login(&w.a, "", &vec![0; size]);
    assert_eq!(envelope.len(), MAX_ENVELOPE);
    let envelope = Blob(envelope);
    let body = Outgoing {
        session: S,
        to: w.b.id(),
        sequence: 1,
        envelope: envelope.clone(),
    };
    let reply = w.call(Method::POST, route::MESSAGES, &a, &body).await;
    assert_eq!(reply.status, 200);
    let inbox: Inbox = w.get(route::MESSAGES, &b).await.json();
    assert_eq!(inbox.messages[0].envelope, envelope);
}

#[tokio::test]
async fn negociacao_inteira_pelas_rotas() {
    let w = World::new();
    let (a, b) = w.meet().await;
    let peers: Peers = w.get(route::PEERS, &a).await.json();
    assert_eq!(peers.peers, [w.b.id()]);
    assert_eq!(w.post(&w.a, &a, w.b.id(), 1).await.status, 200);

    let inbox: Inbox = w.get(route::MESSAGES, &b).await.json();
    let [message] = &inbox.messages[..] else {
        panic!("{inbox:?}")
    };
    assert_eq!((message.from, message.session), (w.a.id(), S));
    let next = format!("{}?after={}", route::MESSAGES, message.cursor);
    assert!(w.get(&next, &b).await.json::<Inbox>().messages.is_empty());

    assert_eq!(w.post(&w.b, &b, w.a.id(), 1).await.status, 200);
    let lease: Lease = w
        .call(Method::POST, route::LEASE, &b, &session_body())
        .await
        .json();
    assert_eq!(lease.valid_for_ms, 45_000);
    let end = w.call(Method::POST, route::END, &a, &session_body()).await;
    assert_eq!(end.status, 200);
    let late = w
        .call(Method::POST, route::LEASE, &b, &session_body())
        .await;
    assert_eq!(late.refusal(), Refusal::NotAvailable);
}

#[tokio::test]
async fn excesso_diz_quanto_esperar() {
    let w = World::new();
    let token = w.enter(&w.a).await;
    let refused = loop {
        let reply = w.get(route::PEERS, &token).await;
        if reply.status != 200 {
            break reply;
        }
    };
    assert_eq!(refused.refusal(), Refusal::TooMany);
    assert_eq!(refused.headers[RETRY_AFTER], "1");
}

// Espera ------------------------------------------------------------------------------------------

/// Espera de mensagens em outra tarefa, já registrada quando esta função termina.
macro_rules! poll {
    ($world:expr, $token:expr, $query:expr) => {{
        let mut poll = Box::pin($world.get($query, $token));
        assert!(futures_now(&mut poll).await.is_none());
        poll
    }};
}

/// Deixa um trabalho andar até onde consegue sem esperar.
async fn futures_now<F: Future + Unpin>(work: &mut F) -> Option<F::Output> {
    tokio::select! {
        biased;
        done = work => Some(done),
        () = tokio::task::yield_now() => None,
    }
}

#[tokio::test(start_paused = true)]
async fn espera_termina_com_a_mensagem_ou_em_quinze_segundos() {
    let w = World::new();
    let (a, b) = w.meet().await;
    let start = Instant::now();
    // Pede mais do que o permitido.
    let empty: Inbox = w.get("/v1/messages?wait_ms=600000", &b).await.json();
    assert!(empty.messages.is_empty());
    assert_eq!(start.elapsed(), Duration::from_secs(15));

    let poll = poll!(w, &b, "/v1/messages?wait_ms=15000");
    tokio::time::sleep(Duration::from_secs(4)).await;
    w.post(&w.a, &a, w.b.id(), 1).await;
    let inbox: Inbox = poll.await.json();
    assert_eq!(inbox.messages.len(), 1);
    assert_eq!(start.elapsed(), Duration::from_secs(19));

    for query in ["wait_ms", "wait_ms=-1", "after=x", "outra=1", "after=1&=2"] {
        let reply = w.get(&format!("/v1/messages?{query}"), &b).await;
        assert_eq!(reply.refusal(), Refusal::Malformed, "{query}");
    }
}

#[tokio::test(start_paused = true)]
async fn espera_desfeita_nao_perde_mensagem() {
    let w = World::new();
    let (a, b) = w.meet().await;
    let poll = poll!(w, &b, "/v1/messages?wait_ms=15000");
    w.post(&w.a, &a, w.b.id(), 1).await;
    // O cliente desistiu com a resposta a caminho.
    drop(poll);
    let inbox: Inbox = w.get(route::MESSAGES, &b).await.json();
    assert_eq!(inbox.messages.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn outra_busca_revogacao_e_encerramento_terminam_a_espera() {
    let w = World::new();
    let (_, b) = w.meet().await;
    let start = Instant::now();
    let old = poll!(w, &b, "/v1/messages?wait_ms=15000");
    let new = poll!(w, &b, "/v1/messages?wait_ms=15000");
    assert!(old.await.json::<Inbox>().messages.is_empty());

    let id = w.b.id();
    w.folder
        .edit(|registry| {
            registry.remove(&id);
            Ok(())
        })
        .unwrap();
    w.service.tick();
    assert_eq!(new.await.refusal(), Refusal::Unauthenticated);

    let a = w.enter(&w.a).await;
    let poll = poll!(w, &a, "/v1/messages?wait_ms=15000");
    w.service.close().await;
    assert_eq!(poll.await.refusal(), Refusal::ShuttingDown);
    assert_eq!(start.elapsed(), Duration::ZERO);
}

// Registro ----------------------------------------------------------------------------------------

#[tokio::test]
async fn registro_mudado_vale_sem_reiniciar_e_danificado_fecha() {
    let w = World::new();
    let (a, _) = w.meet().await;
    let (from, to) = (w.a.id(), w.b.id());
    w.folder
        .edit(|registry| Ok(registry.separate(from, to)))
        .unwrap();
    assert_eq!(w.get(route::PEERS, &a).await.json::<Peers>().peers, [to]);
    w.service.tick();
    assert!(
        w.get(route::PEERS, &a)
            .await
            .json::<Peers>()
            .peers
            .is_empty()
    );

    // Uma leitura ruim é tolerada, e uma boa recomeça a conta. Se continua, ninguém mais é admitido.
    let file = w.path.path().join("registro.json");
    let good = std::fs::read(&file).unwrap();
    for _ in 0..2 {
        std::fs::write(&file, &good).unwrap();
        w.service.tick();
        std::fs::write(&file, "{").unwrap();
        w.service.tick();
        w.service.tick();
        assert_eq!(w.get(route::PEERS, &a).await.status, 200);
    }
    w.service.tick();
    assert_eq!(
        w.get(route::PEERS, &a).await.refusal(),
        Refusal::Unauthenticated
    );
    std::fs::write(&file, good).unwrap();
    w.service.tick();
    // Voltar a ler não devolve o acesso antigo: é preciso entrar de novo.
    assert_eq!(
        w.get(route::PEERS, &a).await.refusal(),
        Refusal::Unauthenticated
    );
    w.enter(&w.a).await;
}

// Relay -------------------------------------------------------------------------------------------

async fn servers(w: &World, token: &str) -> Servers {
    let reply = w
        .call(Method::POST, route::RELAY, token, &session_body())
        .await;
    reply.json()
}

#[tokio::test(start_paused = true)]
async fn relay_por_participante_com_validade_e_teto() {
    let w = World::new();
    let (a, b) = w.negotiate().await;
    let first = servers(&w, &a).await;
    assert_eq!(first.stun, ["stun:stun.example.com:3478"]);
    assert_eq!(first.relay_status, RelayStatus::Ready);
    let relay = first.relay.unwrap();
    assert_eq!(relay.valid_for_ms, RELAY_LIFETIME.as_millis() as u64);
    assert!(relay.max_bits_per_second > 0 && relay.max_packets_per_second > 0);
    let other = servers(&w, &b).await.relay.unwrap();
    assert_ne!(relay.username, other.username);
    assert_eq!(
        servers(&w, &a).await.relay.unwrap().username,
        relay.username
    );
    assert_eq!(w.relay.issued(), [RELAY_LIFETIME; 2]);
    // O uso fica gravado, para a cota valer depois de um reinício.
    assert_eq!(w.folder.usage().unwrap().issued, 2);

    w.call(Method::POST, route::END, &a, &session_body()).await;
    w.service.tick();
    tokio::time::sleep(Duration::from_millis(1)).await;
    let mut revoked = w.relay.revoked();
    revoked.sort();
    assert_eq!(revoked, ["usuario-1", "usuario-2"]);
}

#[tokio::test(start_paused = true)]
async fn ao_sair_o_servidor_revoga_as_credenciais() {
    let w = World::new();
    let (a, _) = w.negotiate().await;
    servers(&w, &a).await;
    w.service.close().await;
    assert_eq!(w.relay.revoked(), ["usuario-1"]);
}

#[tokio::test(start_paused = true)]
async fn sem_relay_a_rota_direta_continua() {
    for mode in [Mode::Down, Mode::BadKey, Mode::Hangs] {
        let w = World::new();
        let (a, _) = w.negotiate().await;
        w.relay.set(mode);
        let start = Instant::now();
        let servers = servers(&w, &a).await;
        assert_eq!(servers.relay_status, RelayStatus::Unavailable);
        assert_eq!(servers.relay, None);
        assert_eq!(servers.stun.len(), 1);
        assert!(start.elapsed() < Duration::from_secs(10));
        let lease = w
            .call(Method::POST, route::LEASE, &a, &session_body())
            .await;
        assert_eq!(lease.status, 200, "{mode:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn quem_desiste_do_relay_nao_perde_a_credencial() {
    let w = World::new();
    let (a, _) = w.negotiate().await;
    w.relay.set(Mode::Hangs);
    let mut asking = Box::pin(servers(&w, &a));
    assert!(futures_now(&mut asking).await.is_none());
    drop(asking);
    w.relay.release();
    let servers = servers(&w, &a).await;
    assert_eq!(servers.relay.unwrap().username, "usuario-1");
    assert_eq!(w.relay.issued().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn sem_gravar_o_uso_nao_ha_credencial() {
    let w = World::new();
    let (a, _) = w.negotiate().await;
    // Uma pasta no lugar do arquivo impede a troca.
    std::fs::create_dir(w.path.path().join("uso-do-relay.json")).unwrap();
    assert_eq!(servers(&w, &a).await.relay_status, RelayStatus::Unavailable);
    assert!(w.relay.issued().is_empty());
}

// O que não pode vazar ----------------------------------------------------------------------------

#[tokio::test]
async fn nada_da_conversa_chega_ao_registro_nem_ao_disco() {
    let w = World::new();
    let (a, b) = w.negotiate().await;
    servers(&w, &a).await;
    w.service.tick();
    let summary = w.service.summary();
    let known = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || " _=/".contains(c);
    assert!(summary.chars().all(known), "{summary}");
    assert!(summary.contains("envelopes=2"), "{summary}");

    let envelope = login(&w.a, "mensagem 1", &[]);
    let secrets = [
        a.clone(),
        b,
        "senha-1".into(),
        "usuario-1".into(),
        Blob(envelope)
            .0
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
        "mensagem".into(),
    ];
    for file in std::fs::read_dir(w.path.path()).unwrap() {
        let file = file.unwrap();
        let name = file.file_name().into_string().unwrap();
        let allowed = ["registro.json", "registro.trava", "uso-do-relay.json"];
        assert!(allowed.contains(&name.as_str()), "{name}");
        let text = std::fs::read_to_string(file.path()).unwrap();
        assert!(secrets.iter().all(|s| !text.contains(s)), "{name}");
    }
    assert!(secrets.iter().all(|s| !summary.contains(s)));
}

#[test]
fn debug_nao_mostra_segredo() {
    let blob = Blob(b"segredo".to_vec());
    let texts = [
        format!(
            "{:?}",
            Challenge {
                challenge: blob.clone()
            }
        ),
        format!(
            "{:?}",
            LoginRequest {
                envelope: blob.clone()
            }
        ),
        format!("{blob:?}"),
        format!(
            "{:?}",
            Presence {
                accepts: vec![],
                visible: true
            }
        ),
    ];
    assert_eq!(texts[2], "Blob(7 bytes)");
    assert!(
        texts
            .iter()
            .all(|t| !t.contains("segredo") && !t.contains("115"))
    );
}
