//! O programa de verdade, como a pessoa que administra o usa.

mod comum;

use std::io::{BufRead, BufReader, Read};
use std::net::{Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

use comum::{S, login, session_body};
use data_encoding::HEXLOWER;
use kkvm_identity::envelope::seal;
use kkvm_identity::{Identity, Moment};
use kkvm_pairing::{Card, card_to_text};
use kkvm_signal_api::{
    Access, Blob, Challenge, Inbox, LoginRequest, MEDIA_TYPE, Outgoing, Presence, Problem, Refusal,
    route,
};
use kkvm_signaling_protocol::{Grants, Inviting, Route};
use reqwest::{Client, Method, Response};
use serde::Serialize;

const ORIGIN: &str = "https://kvm.example.com";

fn program(folder: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kluser-kvm-signal"));
    command
        .arg("--pasta")
        .arg(folder)
        .stdin(Stdio::null())
        .env_remove("KLUSER_KVM_TURN_ID")
        .env_remove("KLUSER_KVM_TURN_CHAVE");
    command
}

fn run(folder: &Path, args: &[&str]) -> Output {
    program(folder).args(args).output().unwrap()
}

fn ok(folder: &Path, args: &[&str]) -> String {
    let output = run(folder, args);
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{args:?}: {error}");
    String::from_utf8(output.stdout).unwrap()
}

fn fails(folder: &Path, args: &[&str]) -> String {
    let output = run(folder, args);
    assert!(!output.status.success(), "{args:?} deveria falhar");
    assert!(output.stdout.is_empty(), "{args:?}");
    String::from_utf8(output.stderr).unwrap()
}

fn key(me: &Identity) -> String {
    HEXLOWER.encode(&me.id())
}

/// Servidor em execução. Guarda tudo o que ele escreve.
struct Server {
    child: Child,
    output: BufReader<std::process::ChildStdout>,
    first: String,
    port: u16,
}

impl Server {
    fn start(folder: &Path, extra: &[&str]) -> Self {
        let mut child = program(folder)
            .args(["servir", "--porta", "0", "--origem", ORIGIN])
            .args(extra)
            .env("KLUSER_KVM_TURN_CHAVE", TURN_KEY)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let mut first = String::new();
        output.read_line(&mut first).unwrap();
        let port = first
            .trim()
            .strip_prefix("porta=")
            .expect("porta")
            .parse()
            .unwrap();
        Self {
            child,
            output,
            first,
            port,
        }
    }

    /// Encerra e devolve tudo o que foi escrito.
    fn finish(mut self) -> String {
        stop(&mut self.child);
        let mut text = std::mem::take(&mut self.first);
        self.output.read_to_string(&mut text).unwrap();
        let mut errors = self.child.stderr.take().unwrap();
        errors.read_to_string(&mut text).unwrap();
        self.child.wait().unwrap();
        text
    }
}

/// Pede para sair, como o sistema faria. No Windows não há esse pedido para um processo sem console.
fn stop(child: &mut Child) {
    #[cfg(unix)]
    {
        let pid = child.id().to_string();
        let sent = Command::new("kill").args(["-TERM", &pid]).status();
        assert!(sent.unwrap().success());
    }
    #[cfg(not(unix))]
    child.kill().unwrap();
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

const TURN_KEY: &str = "k1-SENTINELA-chave-de-servico";

struct Caller {
    http: Client,
    base: String,
    token: String,
}

impl Caller {
    async fn call(&self, method: Method, path: &str, body: &impl Serialize) -> Response {
        self.http
            .request(method, format!("{}{path}", self.base))
            .bearer_auth(&self.token)
            .header("content-type", MEDIA_TYPE)
            .body(serde_json::to_vec(body).unwrap())
            .send()
            .await
            .unwrap()
    }

    async fn enter(port: u16, me: &Identity) -> Result<Self, Refusal> {
        let http = Client::builder().no_proxy().build().unwrap();
        let (base, token) = (format!("http://127.0.0.1:{port}"), String::new());
        let mut caller = Self { http, base, token };
        let challenge = caller.call(Method::POST, route::CHALLENGE, &()).await;
        let Challenge { challenge } = json(challenge).await;
        let envelope = Blob(login(me, ORIGIN, &challenge.0));
        let reply = caller
            .call(Method::POST, route::LOGIN, &LoginRequest { envelope })
            .await;
        if reply.status() != 200 {
            return Err(json::<Problem>(reply).await.error);
        }
        caller.token = json::<Access>(reply).await.token;
        Ok(caller)
    }
}

async fn json<T: serde::de::DeserializeOwned>(reply: Response) -> T {
    assert_eq!(reply.headers()["content-type"], MEDIA_TYPE);
    serde_json::from_slice(&reply.bytes().await.unwrap()).unwrap()
}

// Administração -----------------------------------------------------------------------------------

#[test]
fn administrar_pela_linha_de_comando() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("sinal");
    let [a, b, c] = [1, 2, 3].map(|seed| Identity::from_seed(&[seed; 32]));
    assert!(ok(&folder, &["listar"]).contains("Nenhum computador"));

    // Pela chave, com nome, e pela ficha, que já traz um.
    ok(&folder, &["registrar", &key(&a), "--nome", "Mesa"]);
    let card = Card::new("Notebook", None, Moment::default());
    let card = card_to_text(&seal(&b, &card));
    assert!(ok(&folder, &["registrar", &card]).contains("Notebook"));
    ok(&folder, &["registrar", &key(&c), "--nome=Sala"]);
    ok(&folder, &["permitir", "mesa", "NOTEBOOK"]);
    ok(&folder, &["permitir", &key(&a), &key(&c)[..8]]);

    let list = ok(&folder, &["listar"]);
    assert!(list.contains("encontra: Notebook, Sala") || list.contains("encontra: Sala, Notebook"));
    assert!(list.contains(&key(&a)) && list.contains("Relay ligado"));
    ok(&folder, &["relay", "desligar"]);
    assert!(ok(&folder, &["listar"]).contains("Relay desligado"));

    ok(&folder, &["revogar", "Mesa", "Sala"]);
    ok(&folder, &["revogar", "Notebook"]);
    let list = ok(&folder, &["listar"]);
    assert!(
        !list.contains("Notebook") && !list.contains("encontra: Sala"),
        "{list}"
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&folder), 0o700);
        for file in std::fs::read_dir(&folder).unwrap() {
            assert_eq!(mode(&file.unwrap().path()), 0o600);
        }
    }
}

#[test]
fn erros_de_argumento_nao_repetem_opcoes_nem_valores() {
    let temp = tempfile::tempdir().unwrap();
    for args in [
        &["listar", "--sentinela"][..],
        &["listar", "--sentinela=sim"],
        &["servir", "--origem", ORIGIN, "--origem=sentinela"],
    ] {
        assert!(!fails(temp.path(), args).contains("sentinela"));
    }
}

#[test]
fn engano_na_linha_de_comando_nao_muda_nada() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path();
    let (a, b) = (Identity::from_seed(&[1; 32]), Identity::from_seed(&[2; 32]));
    ok(folder, &["registrar", &key(&a), "--nome", "Mesa"]);
    let before = std::fs::read(folder.join("registro.json")).unwrap();
    let mut card = card_to_text(&seal(&b, &Card::new("X", None, Moment::default())));
    card.pop();
    let low_order = "0".repeat(64);
    let looks_like_key = key(&a)[..8].to_owned();
    for args in [
        &["registrar"][..],
        &["registrar", &key(&b)],
        &["registrar", &key(&b), "--nome", "MESA"],
        &["registrar", &key(&b), "--nome", &looks_like_key],
        &["registrar", &key(&b), "--nome"],
        &["registrar", &key(&b), "--nome", "B", "--nome", "C"],
        &["registrar", &key(&b), "--apelido", "B"],
        &["registrar", &key(&b)[1..], "--nome", "B"],
        &["registrar", &low_order, "--nome", "B"],
        &["registrar", &card],
        &["permitir", "Mesa", "Mesa"],
        &["permitir", "Mesa", "Outro"],
        &["revogar", "Outro"],
        &["revogar", &key(&a)[..7]],
        &["relay"],
        &["relay", "talvez"],
        &["apagar"],
    ] {
        fails(folder, args);
    }
    assert_eq!(std::fs::read(folder.join("registro.json")).unwrap(), before);
}

#[test]
fn comandos_ao_mesmo_tempo_nao_se_perdem() {
    let temp = tempfile::tempdir().unwrap();
    let children: Vec<_> = (1..=8u8)
        .map(|seed| {
            let key = key(&Identity::from_seed(&[seed; 32]));
            let name = format!("Computador {seed}");
            let mut command = program(temp.path());
            command.args(["registrar", &key, "--nome", &name]);
            command.stdout(Stdio::null()).spawn().unwrap()
        })
        .collect();
    for mut child in children {
        assert!(child.wait().unwrap().success());
    }
    assert_eq!(ok(temp.path(), &["listar"]).matches("chave:").count(), 8);
}

#[test]
fn registro_danificado_nao_e_apagado() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("registro.json");
    for text in [
        "{",
        r#"{"version":2,"installations":[],"pairs":[],"relay":true}"#,
    ] {
        std::fs::write(&file, text).unwrap();
        for args in [
            &["listar"][..],
            &["relay", "ligar"],
            &["servir", "--origem", ORIGIN],
        ] {
            assert!(fails(temp.path(), args).contains("danificado"), "{args:?}");
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    }
}

#[test]
fn servir_recusa_configuracao_insegura() {
    let temp = tempfile::tempdir().unwrap();
    for args in [
        &["servir"][..],
        &["servir", "--origem", "http://kvm.example.com"],
        &["servir", "--origem", "http://127.0.0.1"],
        &["servir", "--origem", "https://kvm.example.com/caminho"],
        &["servir", "--origem", "https://pessoa:senha@kvm.example.com"],
        &["servir", "--origem", "kvm.example.com"],
        &["servir", "--origem", ORIGIN, "--endereco", "0.0.0.0"],
        &["servir", "--origem", ORIGIN, "--porta", "0.0.0.0:80"],
        &["servir", "--origem", ORIGIN, "--stun", "https://x"],
        &["servir", "--origem", ORIGIN, "--turn-id", "abc123"],
        &["servir", "--origem", ORIGIN, "--turn-chave", "nao-existe"],
        &[
            "servir",
            "--origem",
            ORIGIN,
            "--turn-id",
            "abc123",
            "--turn-chave",
            "nao-existe",
        ],
    ] {
        fails(temp.path(), args);
    }
}

// Serviço -----------------------------------------------------------------------------------------

/// Endereço deste computador na rede, se houver. Não envia nada: só pergunta ao sistema por onde
/// sairia um pacote para um endereço de documentação.
fn network_address() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    match socket.local_addr().ok()? {
        SocketAddr::V4(address) if !address.ip().is_loopback() => Some(*address.ip()),
        _ => None,
    }
}

#[test]
fn so_escuta_em_loopback() {
    let temp = tempfile::tempdir().unwrap();
    let server = Server::start(temp.path(), &["--turn-id", "abc123"]);
    let reach = |ip: Ipv4Addr| {
        let address = SocketAddr::from((ip, server.port));
        TcpStream::connect_timeout(&address, Duration::from_secs(2)).is_ok()
    };
    assert!(reach(Ipv4Addr::LOCALHOST));
    match network_address() {
        Some(ip) => assert!(!reach(ip)),
        None => eprintln!("sem rede neste computador: conferido só o loopback"),
    }
}

/// Passa segredos-sentinela por tudo o que o servidor recebe, e procura cada um deles no que ele
/// escreveu e no que ele gravou.
#[tokio::test]
async fn sentinelas_nao_aparecem_no_registro_nem_no_disco() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path();
    let (a, b) = (Identity::from_seed(&[1; 32]), Identity::from_seed(&[2; 32]));
    ok(folder, &["registrar", &key(&a), "--nome", "SENTINELA-UM"]);
    ok(folder, &["registrar", &key(&b), "--nome", "SENTINELA-DOIS"]);
    ok(folder, &["permitir", "SENTINELA-UM", "SENTINELA-DOIS"]);
    // O provedor real nunca é chamado: nenhuma credencial é pedida.
    let server = Server::start(folder, &["--turn-id", "SENTINELA-id"]);

    let ca = Caller::enter(server.port, &a).await.unwrap();
    let cb = Caller::enter(server.port, &b).await.unwrap();
    for (caller, other, visible) in [(&ca, b.id(), false), (&cb, a.id(), true)] {
        let body = Presence {
            accepts: vec![other],
            visible,
        };
        assert_eq!(
            caller
                .call(Method::PUT, route::PRESENCE, &body)
                .await
                .status(),
            200
        );
    }
    let now = Moment::default();
    let grants = Grants {
        input: true,
        video: true,
    };
    let (inviting, invite) = Inviting::new(&a, b.id(), grants, Route::Online, now).unwrap();
    let session = inviting.session().0;
    let envelope = Blob(invite.clone());
    let body = Outgoing {
        session,
        to: b.id(),
        sequence: 1,
        envelope,
    };
    assert_eq!(
        ca.call(Method::POST, route::MESSAGES, &body).await.status(),
        200
    );
    let inbox: Inbox = json(cb.call(Method::GET, route::MESSAGES, &()).await).await;
    assert_eq!(inbox.messages[0].envelope.0, invite);

    // Pedidos estranhos, com a sentinela em cada lugar possível.
    let weird = ca.http.post(format!("{}/SENTINELA?SENTINELA=1", ca.base));
    let weird = weird
        .header("x-forwarded-for", "192.0.2.55")
        .header("cookie", "a=SENTINELA");
    assert_eq!(weird.body("SENTINELA").send().await.unwrap().status(), 404);
    let broken = ca.call(Method::POST, route::LEASE, &"SENTINELA").await;
    assert_eq!(broken.status(), 400);

    // O acesso de antes não vale depois de um reinício, e a sessão sumiu.
    let written = server.finish();
    let server = Server::start(folder, &["--turn-id", "SENTINELA-id"]);
    let stale = Caller {
        base: format!("http://127.0.0.1:{}", server.port),
        ..ca
    };
    let reply = stale
        .call(Method::POST, route::LEASE, &session_body())
        .await;
    assert_eq!(json::<Problem>(reply).await.error, Refusal::Unauthenticated);
    let ca = Caller::enter(server.port, &a).await.unwrap();
    let reply = ca.call(Method::POST, route::LEASE, &session_body()).await;
    assert_eq!(json::<Problem>(reply).await.error, Refusal::NotAvailable);

    // Retirado enquanto o servidor roda.
    ok(folder, &["revogar", "SENTINELA-UM"]);
    let gone = async {
        while ca.call(Method::GET, route::PEERS, &()).await.status() == 200 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), gone)
        .await
        .unwrap();
    assert_eq!(
        Caller::enter(server.port, &a).await.err(),
        Some(Refusal::NotRegistered)
    );
    let written = written + &server.finish();

    let secrets = [
        "SENTINELA".to_owned(),
        TURN_KEY.to_owned(),
        "192.0.2.55".to_owned(),
        cb.token.clone(),
        ca.token.clone(),
        stale.token.clone(),
        key(&a),
        key(&b),
        HEXLOWER.encode(&session),
        HEXLOWER.encode(&S),
        HEXLOWER.encode(&invite),
        data_encoding::BASE64URL_NOPAD.encode(&invite),
    ];
    for secret in &secrets {
        assert!(!written.contains(secret), "vazou no registro: {secret}");
    }
    #[cfg(unix)]
    assert!(written.contains("fim presentes="), "{written}");
    // No disco, só o registro de quem administra, que tem nomes e chaves e nada da conversa.
    for file in std::fs::read_dir(folder).unwrap() {
        let file = file.unwrap();
        let name = file.file_name().into_string().unwrap();
        assert!(
            ["registro.json", "registro.trava"].contains(&name.as_str()),
            "{name}"
        );
        let text = std::fs::read_to_string(file.path()).unwrap();
        for secret in secrets[1..6].iter().chain(&secrets[8..]) {
            assert!(!text.contains(secret), "vazou em {name}");
        }
    }
}
