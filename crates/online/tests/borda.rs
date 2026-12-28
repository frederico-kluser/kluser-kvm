//! A porta de entrada: códigos, cookies, vencimento no meio do uso e tudo o que ela responde no lugar do
//! sinalizador.

mod comum;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::Duration;

use axum::http::Method;
use comum::{Mode, World, abandon, code_at, failed, gate_profile, ids, receive};
use kkvm_online::{OnlineError, Server, ServerProfile};
use kkvm_signal_api::{MEDIA_TYPE, route};
use kkvm_signaling_protocol::SessionId;
use tokio::net::{TcpListener, TcpSocket};

const S: SessionId = SessionId([7; 16]);

#[tokio::test]
async fn dois_computadores_entram_em_janelas_distintas() {
    let w = World::start().await;
    let (a, b) = (w.server(), w.server());
    assert_eq!(failed(a.knock().await), OnlineError::CodeNeeded);

    let code = w.gate().code();
    let edge_a = a.enter(&code).await.unwrap();
    // O mesmo código no outro computador, antes de o autenticador mostrar o próximo.
    let refused = failed(b.enter(&code).await);
    assert_eq!(refused, OnlineError::CodeReused);
    assert!(!refused.to_string().contains(&code));
    assert_eq!(failed(b.knock().await), OnlineError::CodeNeeded);

    let next = w.gate().next_window();
    let edge_b = b.enter(&next).await.unwrap();
    // Cada um tem o próprio cookie, e os dois autenticam ao mesmo tempo.
    let _a = edge_a.authenticate(w.a.clone()).await.unwrap();
    let _b = edge_b.authenticate(w.b.clone()).await.unwrap();
    assert!(a.knock().await.is_ok() && b.knock().await.is_ok());
}

#[tokio::test]
async fn codigo_errado_malformado_e_tentativas_demais() {
    let w = World::start().await;
    let server = w.server();
    // O que não é código nem chega à borda, para não gastar tentativa.
    for text in [
        "",
        "12345",
        "123456789",
        "12a456",
        "１２３４５６",
        "123456&x=1",
    ] {
        assert_eq!(failed(server.enter(text).await), OnlineError::CodeMalformed);
    }
    assert_eq!(w.gate().log.len(), 0);

    let wrong = code_at(5);
    for _ in 0..5 {
        assert_eq!(
            failed(server.enter(&wrong).await),
            OnlineError::CodeRejected(None)
        );
    }
    // Agora nem o código certo serve, e a recusa não se confunde com código errado.
    let right = w.gate().code();
    assert_eq!(
        failed(server.enter(&right).await),
        OnlineError::TooManyCodes
    );
    assert_eq!(failed(server.knock().await), OnlineError::EdgeRefused);
}

#[tokio::test]
async fn codigo_digitado_com_espacos_vale() {
    let w = World::start().await;
    let code = w.gate().code();
    let spaced = format!(" {} {}\n", &code[..3], &code[3..]);
    assert!(w.server().enter(&spaced).await.is_ok());
}

#[tokio::test]
async fn relogio_errado_aparece_na_recusa_do_codigo() {
    let w = World::start().await;
    let server = w.server();
    assert_eq!(
        failed(server.enter(&code_at(5)).await),
        OnlineError::CodeRejected(None)
    );
    assert_eq!(server.clock_skew(), None);

    // A borda diz que são 10 min antes do que este computador acha.
    let there = std::time::SystemTime::now() - Duration::from_secs(620);
    w.gate().date = Some(httpdate::fmt_http_date(there));
    let OnlineError::CodeRejected(Some(skew)) = failed(server.enter(&code_at(5)).await) else {
        panic!("a recusa não fala do relógio");
    };
    assert!((619..660).contains(&skew.ahead), "{}", skew.ahead);
    let text = OnlineError::CodeRejected(Some(skew)).to_string();
    assert!(text.contains("10 min adiantado"), "{text}");
    assert_eq!(server.clock_skew(), Some(skew));
}

/// Com o cookie da borda e nada mais, o sinalizador não libera nada.
#[tokio::test]
async fn cookie_sem_prova_da_instalacao_nao_libera_nada() {
    let w = World::start().await;
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let origin = format!("http://127.0.0.1:{}", w.port);
    let code = w.gate().code();
    let form = http.post(format!("{origin}/entrar"));
    let form = form.body(format!("codigo={code}")).send().await.unwrap();
    let cookie = form.headers()["set-cookie"].to_str().unwrap();
    let cookie = cookie.split(';').next().unwrap().to_owned();
    assert!(cookie.starts_with("porta="));

    let session = r#"{"session":"07070707070707070707070707070707"}"#;
    for (method, path, body) in [
        (
            reqwest::Method::PUT,
            route::PRESENCE,
            r#"{"accepts":[],"visible":true}"#,
        ),
        (reqwest::Method::GET, route::PEERS, ""),
        (reqwest::Method::GET, route::MESSAGES, ""),
        (reqwest::Method::POST, route::MESSAGES, "{}"),
        (reqwest::Method::POST, route::LEASE, session),
        (reqwest::Method::POST, route::RELAY, session),
        (reqwest::Method::POST, route::END, session),
    ] {
        let request = http.request(method, format!("{origin}{path}"));
        let answer = request
            .header("cookie", &cookie)
            .header("content-type", MEDIA_TYPE)
            .body(body)
            .send()
            .await
            .unwrap();
        // Quem recusa é o sinalizador, e não a borda.
        assert_eq!(answer.status(), 401, "{path}");
        assert_eq!(answer.headers()["content-type"], MEDIA_TYPE, "{path}");
    }

    // Uma instalação que ninguém registrou passa pela borda e para ali.
    let server = w.server();
    let edge = w.open(&server).await;
    let stranger = Arc::new(kkvm_identity::Identity::from_seed(&[9; 32]));
    assert_eq!(
        failed(edge.authenticate(stranger).await),
        OnlineError::NotRegistered
    );
    // E a recusa não prende o lugar: a registrada entra em seguida.
    assert!(edge.authenticate(w.a.clone()).await.is_ok());
}

/// A borda vence no meio de uma negociação. Nenhuma operação toma a página de entrada por resposta, e o
/// código só pode ser digitado depois de sair do modo online.
#[tokio::test]
async fn borda_vencida_durante_o_uso_exige_voltar_ao_modo_local() {
    let w = World::start().await;
    let server = w.server();
    let a = w
        .open(&server)
        .await
        .authenticate(w.a.clone())
        .await
        .unwrap();
    let b = w.join(&w.b).await;
    a.announce(&[w.b.id()], false).await.unwrap();
    b.announce(&[w.a.id()], true).await.unwrap();
    let peer = a.peers().await.unwrap()[0];
    let hello = |text: &str| {
        kkvm_signaling_protocol::cancel(&w.a, w.b.id(), SessionId([text.len() as u8; 16]))
    };
    a.send(peer, S, hello("um")).await.unwrap();
    assert_eq!(receive(&b).await.session, S);

    for mode in [
        Mode::Gated,
        Mode::PlainForm,
        Mode::Elsewhere("/entrar".into()),
    ] {
        w.gate().expire();
        w.gate().mode = mode;
        assert_eq!(
            failed(a.send(peer, S, hello("dois")).await),
            OnlineError::EdgeExpired
        );
        assert_eq!(failed(a.next().await), OnlineError::EdgeExpired);
        assert_eq!(failed(a.renew(S).await), OnlineError::EdgeExpired);
        assert_eq!(failed(a.relay(S).await), OnlineError::EdgeExpired);
        assert_eq!(failed(a.peers().await), OnlineError::EdgeExpired);
        assert_eq!(
            failed(a.announce(&[w.b.id()], false).await),
            OnlineError::EdgeExpired
        );
    }
    w.gate().mode = Mode::Gated;

    // Ainda no modo online, nenhum código sai daqui.
    let before = w.gate().count("/entrar");
    let code = w.gate().next_window();
    assert_eq!(failed(server.enter(&code).await), OnlineError::StillOnline);
    assert_eq!(w.gate().count("/entrar"), before);

    drop(a);
    let edge = server.enter(&code).await.unwrap();
    let a = edge.authenticate(w.a.clone()).await.unwrap();
    assert!(a.peers().await.is_ok());
}

#[tokio::test]
async fn uma_instalacao_por_servidor() {
    let w = World::start().await;
    let edge = w.open(&w.server()).await;
    let first = edge.authenticate(w.a.clone()).await.unwrap();
    assert_eq!(
        failed(edge.authenticate(w.a.clone()).await),
        OnlineError::StillOnline
    );
    drop(first);
    assert!(edge.authenticate(w.a.clone()).await.is_ok());
}

/// Um desvio para fora é erro, e o outro endereço não recebe conexão alguma, muito menos o cookie.
#[tokio::test]
async fn desvio_para_outra_origem_nao_e_seguido() {
    let w = World::start().await;
    let elsewhere = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = format!("http://{}/", elsewhere.local_addr().unwrap());
    let visits = Arc::new(AtomicUsize::new(0));
    let seen = visits.clone();
    tokio::spawn(async move {
        while elsewhere.accept().await.is_ok() {
            seen.fetch_add(1, SeqCst);
        }
    });

    let server = w.server();
    let a = w
        .open(&server)
        .await
        .authenticate(w.a.clone())
        .await
        .unwrap();
    w.gate().mode = Mode::Elsewhere(target);
    assert_eq!(failed(server.knock().await), OnlineError::Elsewhere);
    assert_eq!(failed(a.peers().await), OnlineError::Elsewhere);
    assert_eq!(failed(a.next().await), OnlineError::Elsewhere);
    drop(a);
    let code = w.gate().next_window();
    assert_eq!(failed(server.enter(&code).await), OnlineError::Elsewhere);
    assert_eq!(visits.load(SeqCst), 0);
}

#[tokio::test]
async fn cada_falha_da_borda_tem_nome() {
    let w = World::start().await;
    let server = w.server();
    w.open(&server).await;
    for (status, meaning) in [
        (404, OnlineError::NotPublished),
        (403, OnlineError::EdgeRefused),
        (418, OnlineError::Protocol),
    ] {
        w.gate().mode = Mode::Broken(status);
        assert_eq!(failed(server.knock().await), meaning, "{status}");
    }
    // Um limite de pedidos passa sozinho. Na resposta a um código, é de códigos que ele fala.
    w.gate().mode = Mode::Broken(429);
    let limited = failed(server.knock().await);
    assert!(matches!(limited, OnlineError::TooMany(_)), "{limited:?}");
    let code = w.gate().code();
    assert_eq!(
        failed(w.server().enter(&code).await),
        OnlineError::TooManyCodes
    );
    let posted = w.gate().count("/entrar");
    // Algo que se diz sinalizador e não fala a língua dele, ou pede uma assinatura grande demais.
    let long = format!(r#"{{"challenge":"{}"}}"#, "A".repeat(100));
    for body in ["", "<form>", "{}", r#"{"challenge":1}"#, &long] {
        w.gate().mode = Mode::Forged(body.into());
        assert_eq!(
            failed(server.knock().await),
            OnlineError::Protocol,
            "{body}"
        );
    }
    // Túnel de pé e sinalizador desligado. O código sai uma vez só: repetido, seria recusado.
    w.gate().mode = Mode::Broken(502);
    let code = w.gate().next_window();
    assert_eq!(
        failed(w.server().enter(&code).await),
        OnlineError::ServerDown
    );
    assert_eq!(w.gate().count("/entrar"), posted + 1);
    // Perguntar pode ser repetido, então insiste um pouco antes de desistir.
    let before = w.gate().log.len();
    assert_eq!(failed(server.knock().await), OnlineError::ServerDown);
    assert!(w.gate().log.len() > before + 1);
    w.gate().mode = Mode::Gated;
    assert!(server.knock().await.is_ok());
}

#[tokio::test]
async fn ninguem_no_endereco() {
    // Reservada e sem ninguém escutando, para que outro teste não a use.
    let reserved = TcpSocket::new_v4().unwrap();
    reserved.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let port = reserved.local_addr().unwrap().port();
    let server = Server::new(ServerProfile::loopback(port, None).unwrap()).unwrap();
    assert_eq!(failed(server.knock().await), OnlineError::Unreachable);
}

#[tokio::test]
async fn perfil_sem_porta_de_entrada_diante_de_uma() {
    let w = World::start().await;
    let profile = ServerProfile::loopback(w.port, None).unwrap();
    let server = Server::new(profile).unwrap();
    assert_eq!(failed(server.knock().await), OnlineError::GateUnknown);
    let code = w.gate().code();
    assert_eq!(failed(server.enter(&code).await), OnlineError::GateUnknown);
    assert_eq!(w.gate().count("/entrar"), 0);
}

/// Sem o cookie que explica a recusa, ela ainda é percebida: basta ver se a borda abriu.
#[tokio::test]
async fn borda_que_nao_explica_a_recusa() {
    let w = World::start().await;
    let mut gate = gate_profile();
    gate.reason = None;
    let server = Server::new(ServerProfile::loopback(w.port, Some(gate)).unwrap()).unwrap();
    let code = w.gate().code();
    server.enter(&code).await.unwrap();
    // Já aberta, um código a mais não atrapalha: quem responde é o sinalizador.
    assert!(server.enter(&code).await.is_ok());
    w.gate().expire();
    assert_eq!(
        failed(server.enter(&code).await),
        OnlineError::CodeRejected(None)
    );
}

#[tokio::test]
async fn desistir_de_entrar_nao_desperdica_o_codigo() {
    let w = World::start().await;
    let server = w.server();
    let code = w.gate().code();
    // Desiste depois de o pedido sair, e antes de a resposta chegar.
    abandon(server.enter(&code)).await;
    while w.gate().count("/v1/challenge") == 0 {
        tokio::task::yield_now().await;
    }
    assert!(server.knock().await.is_ok());
    assert_eq!(w.gate().count("/entrar"), 1);
}

/// O servidor pode reiniciar, ou o desafio vencer, entre as duas metades da entrada.
#[tokio::test]
async fn desafio_perdido_no_caminho_e_trocado() {
    let w = World::start().await;
    let edge = w.open(&w.server()).await;
    let refusal = r#"{"error":"bad-challenge"}"#;
    w.gate().once = Some((Method::POST, route::LOGIN, 401, refusal));
    assert!(edge.authenticate(w.a.clone()).await.is_ok());
    assert_eq!(w.gate().count(route::LOGIN), 2);
}

#[tokio::test]
async fn certificado_desconhecido_e_recusado() {
    use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};

    let made = rcgen::generate_simple_self_signed(["localhost".to_owned()]).unwrap();
    let key = PrivatePkcs8KeyDer::from(made.signing_key.serialize_der());
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![made.cert.der().clone()], PrivateKeyDer::Pkcs8(key))
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let finished = Arc::new(AtomicUsize::new(0));
    let count = finished.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            // O cliente desiste antes de mandar qualquer coisa.
            if acceptor.accept(stream).await.is_ok() {
                count.fetch_add(1, SeqCst);
            }
        }
    });
    let profile = ServerProfile::new(&format!("https://localhost:{port}"), None).unwrap();
    let server = Server::new(profile).unwrap();
    assert_eq!(failed(server.knock().await), OnlineError::Certificate);
    assert_eq!(finished.load(SeqCst), 0);
}

#[tokio::test]
async fn nada_secreto_aparece_na_depuracao() {
    let w = World::start().await;
    let server = w.server();
    let code = w.gate().next_window();
    let edge = server.enter(&code).await.unwrap();
    let a = edge.authenticate(w.a.clone()).await.unwrap();
    let text = format!("{server:?} {edge:?} {a:?}");
    assert!(!text.contains("passe") && !text.contains(&code));
    assert!(!text.contains("127.0.0.1"));
    a.announce(&[w.b.id()], false).await.unwrap();
    let b = w.join(&w.b).await;
    b.announce(&[w.a.id()], true).await.unwrap();
    let peers = a.peers().await.unwrap();
    assert_eq!(ids(&peers), [w.b.id()]);
    assert_eq!(format!("{peers:?}"), "[KnownPeer(..)]");
    let incoming = kkvm_online::Incoming {
        from: peers[0],
        session: S,
        envelope: vec![17; 10],
    };
    assert_eq!(format!("{incoming:?}"), "Incoming { bytes: 10 }");
}
