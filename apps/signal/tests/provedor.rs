//! Adaptador do provedor de relay contra um servidor falso em loopback. O provedor real não é
//! chamado.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::Response;
use kkvm_signal::relay::{
    Cloudflare, Credential, KeyError, RelayFailure, RelayProvider, ServiceKey,
};
use tokio::net::TcpListener;
use zeroize::Zeroizing;

const KEY: &str = "k1-chave-ficticia-de-teste";

fn memory(key: &str) -> ServiceKey {
    ServiceKey::Memory(Zeroizing::new(key.into()))
}

/// O que o servidor falso recebeu: método, caminho, autorização, tipo e corpo.
type Seen = Arc<Mutex<Vec<[String; 5]>>>;

/// Servidor que responde sempre a mesma coisa, com um desvio para outro caminho dele.
async fn provider(status: u16, answer: &str) -> (Cloudflare, Seen, String) {
    let (seen, answer) = (Seen::default(), answer.to_owned());
    let log = seen.clone();
    let app = Router::new().fallback(move |request: Request| async move {
        let (parts, body) = request.into_parts();
        let header = |name: &str| {
            let value = parts.headers.get(name);
            value.map_or(String::new(), |v| v.to_str().unwrap().to_owned())
        };
        let entry = [
            parts.method.to_string(),
            parts.uri.path().to_owned(),
            header("authorization"),
            header("content-type"),
            String::from_utf8(to_bytes(body, 4096).await.unwrap().to_vec()).unwrap(),
        ];
        log.lock().unwrap().push(entry);
        Response::builder()
            .status(StatusCode::from_u16(status).unwrap())
            .header("location", "/outro")
            .body(Body::from(answer))
            .unwrap()
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (
        Cloudflare::at(&base, "abc123", memory(KEY)).unwrap(),
        seen,
        base,
    )
}

/// Resposta com a forma documentada pelo provedor, com valores inventados.
const GOOD: &str = r#"{"iceServers":[
    {"urls":["stun:stun.example.com:3478"]},
    {"urls":["turn:turn.example.com:3478?transport=udp","http://outro.example.com/",
             "turns:turn.example.com:443?transport=tcp"],
     "username":"usuario","credential":"senha","novo":1}],"outro":true}"#;

#[tokio::test]
async fn pede_credencial_como_a_documentacao_manda() {
    let (provider, seen, _) = provider(201, GOOD).await;
    let credential = provider.issue(Duration::from_secs(4500)).await.unwrap();
    let expected = Credential {
        urls: vec![
            "turn:turn.example.com:3478?transport=udp".into(),
            "turns:turn.example.com:443?transport=tcp".into(),
        ],
        username: "usuario".into(),
        password: "senha".into(),
    };
    assert_eq!(credential, expected);
    let seen = seen.lock().unwrap();
    let request = seen[0].each_ref().map(String::as_str);
    let path = "/v1/turn/keys/abc123/credentials/generate-ice-servers";
    let bearer = format!("Bearer {KEY}");
    assert_eq!(
        request,
        ["POST", path, &bearer, "application/json", r#"{"ttl":4500}"#]
    );
}

#[tokio::test]
async fn revoga_mesmo_com_usuario_estranho() {
    let (provider, seen, _) = provider(204, "").await;
    provider.revoke("a/../b?c#d e").await.unwrap();
    let seen = seen.lock().unwrap();
    let path = "/v1/turn/keys/abc123/credentials/a%2F..%2Fb%3Fc%23d%20e/revoke";
    assert_eq!(seen[0][..2], ["POST", path]);
    assert_eq!(seen[0][3..], ["", ""]);
}

#[tokio::test]
async fn resposta_que_nao_serve_vira_falha() {
    // Serviria, se não fosse o tamanho.
    let huge = GOOD.replace(
        "\"novo\":1",
        &format!("\"novo\":\"{}\"", "a".repeat(20_000)),
    );
    let no_relay = r#"{"iceServers":[{"urls":["http://x/"],"username":"u","credential":"s"}]}"#;
    let odd_name = GOOD.replace("\"usuario\"", "\"usuário com espaço\"");
    for (status, answer, failure) in [
        (401, "", RelayFailure::Key),
        (403, "", RelayFailure::Key),
        (404, "", RelayFailure::Key),
        (200, GOOD, RelayFailure::Unavailable),
        // Um redirecionamento levaria a chave a outro lugar.
        (302, "", RelayFailure::Unavailable),
        (429, "", RelayFailure::Unavailable),
        (500, "", RelayFailure::Unavailable),
        (201, "", RelayFailure::Unavailable),
        (201, "<html>", RelayFailure::Unavailable),
        (201, r#"{"iceServers":[]}"#, RelayFailure::Unavailable),
        (201, no_relay, RelayFailure::Unavailable),
        (201, &odd_name, RelayFailure::Unavailable),
        (201, &huge, RelayFailure::Unavailable),
    ] {
        let (provider, seen, _) = provider(status, answer).await;
        let result = provider.issue(Duration::from_secs(60)).await;
        assert_eq!(result, Err(failure), "{status} {answer:.40}");
        assert_eq!(seen.lock().unwrap().len(), 1);
    }
    // Ninguém escutando.
    let unused = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/", unused.local_addr().unwrap());
    drop(unused);
    let provider = Cloudflare::at(&base, "abc123", memory(KEY)).unwrap();
    let result = provider.issue(Duration::from_secs(60)).await;
    assert_eq!(result, Err(RelayFailure::Unavailable));
}

#[test]
fn chave_mal_formada_aparece_ao_iniciar() {
    for key in [
        "",
        "curta",
        "com espaço no meio da chave",
        "k1-quebra\nde-linha-no-meio",
    ] {
        let error = Cloudflare::new("abc123", memory(key)).unwrap_err();
        assert_eq!(error, KeyError::Malformed, "{key:?}");
    }
    for id in ["", "a/b", "a b", "../x"] {
        assert_eq!(
            Cloudflare::new(id, memory(KEY)).unwrap_err(),
            KeyError::Malformed,
            "{id}"
        );
    }
    let provider = Cloudflare::new("abc123", memory(KEY)).unwrap();
    assert!(!format!("{provider:?}").contains(KEY));
}

#[tokio::test]
async fn trocar_o_arquivo_troca_a_chave() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("chave");
    let write = |text: &str| {
        std::fs::write(&path, text).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600))
            .unwrap();
    };
    let missing = Cloudflare::new("abc123", ServiceKey::File(path.clone())).unwrap_err();
    assert_eq!(missing, KeyError::Unreadable);

    write("k1-primeira-chave-ficticia\n");
    let (_, seen, base) = provider(201, GOOD).await;
    let provider = Cloudflare::at(&base, "abc123", ServiceKey::File(path.clone())).unwrap();
    provider.issue(Duration::from_secs(60)).await.unwrap();
    write("k1-segunda-chave-ficticia\n");
    provider.issue(Duration::from_secs(60)).await.unwrap();
    std::fs::remove_file(&path).unwrap();
    let gone = provider.issue(Duration::from_secs(60)).await;
    assert_eq!(gone, Err(RelayFailure::Key));
    let seen = seen.lock().unwrap();
    let keys: Vec<_> = seen.iter().map(|request| request[2].as_str()).collect();
    assert_eq!(
        keys,
        [
            "Bearer k1-primeira-chave-ficticia",
            "Bearer k1-segunda-chave-ficticia"
        ]
    );
}

#[cfg(unix)]
#[test]
fn chave_que_outras_contas_podem_ler_e_recusada() {
    use std::os::unix::fs::PermissionsExt;
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("chave");
    std::fs::write(&path, KEY).unwrap();
    for (mode, ok) in [(0o644, false), (0o640, false), (0o600, true), (0o400, true)] {
        std::fs::set_permissions(&path, PermissionsExt::from_mode(mode)).unwrap();
        let read = ServiceKey::File(path.clone()).read();
        assert_eq!(read.is_ok(), ok, "{mode:o}");
    }
}
