//! O servidor TURN: o `coturn` do sistema, com certificados feitos na hora.

use std::fs;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair, KeyUsagePurpose,
};

use crate::network::{SERVER, call};
use crate::talk::Relay;

/// Nome que os computadores conhecem, por um arquivo `hosts` do laboratório.
pub const NAME: &str = "relay.example.com";
const USER: &str = "pessoa";
const PASSWORD: &str = "senha de ensaio";

pub struct Authority(CertifiedIssuer<'static, KeyPair>);

impl Authority {
    pub fn new() -> Result<Self, String> {
        let mut params = params("Autoridade de ensaio", Vec::new())?;
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        let key = KeyPair::generate().map_err(|e| e.to_string())?;
        let made = CertifiedIssuer::self_signed(params, key);
        made.map(Self).map_err(|e| e.to_string())
    }

    /// Grava um certificado deste nome e a chave dele.
    fn certify(&self, name: &str) -> Result<(), String> {
        let mut params = params(name, vec![name.to_owned()])?;
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        params.use_authority_key_identifier_extension = true;
        let key = KeyPair::generate().map_err(|e| e.to_string())?;
        let made = params.signed_by(&key, &self.0).map_err(|e| e.to_string())?;
        let wrote = fs::write(CERTIFICATE, made.pem());
        let wrote = wrote.and_then(|()| fs::write(KEY, key.serialize_pem()));
        wrote.map_err(|e| e.to_string())
    }

    /// O que um computador recebe para usar o servidor por estes endereços.
    pub fn access(&self, urls: &[&str]) -> Relay {
        Relay {
            urls: urls.iter().map(|u| (*u).to_owned()).collect(),
            username: USER.into(),
            credential: PASSWORD.into(),
            authority: self.0.der().to_vec(),
        }
    }
}

const CERTIFICATE: &str = "/run/lab/servidor.pem";
const KEY: &str = "/run/lab/servidor.key";

fn params(name: &str, names: Vec<String>) -> Result<CertificateParams, String> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.map_err(|e| e.to_string())?;
    let day = Duration::from_secs(24 * 3_600);
    let epoch = rcgen::date_time_ymd(1970, 1, 1);
    let mut params = CertificateParams::new(names).map_err(|e| e.to_string())?;
    params.not_before = epoch + (now - day);
    params.not_after = epoch + (now + 30 * day);
    params.distinguished_name.push(DnType::CommonName, name);
    Ok(params)
}

/// O servidor no ar. Escuta UDP e TCP na 3478 e TLS na 443.
pub struct Server(Child);

impl Server {
    /// `name` é o do certificado, e `quota` quantas reservas a credencial pode ter ao mesmo tempo.
    pub fn start(authority: &Authority, name: &str, quota: u32) -> Result<Self, String> {
        authority.certify(name)?;
        let log = fs::File::create("/run/lab/servidor.log").map_err(|e| e.to_string())?;
        let child = Command::new("ip")
            .args(["netns", "exec", "servidor", "turnserver", "-n", "--no-cli"])
            .args(["--listening-ip", SERVER, "--relay-ip", SERVER])
            .args(["--listening-port", "3478", "--tls-listening-port", "443"])
            .args(["--cert", CERTIFICATE, "--pkey", KEY, "--no-dtls"])
            .args(["--lt-cred-mech", "--realm", "ensaio"])
            .args(["--user", &format!("{USER}:{PASSWORD}")])
            .args(["--user-quota", &quota.to_string()])
            // O número que assina os pedidos muda a cada tanto, como em um serviço de verdade.
            .arg("--stale-nonce=100")
            .args(["--userdb", "/run/lab/turndb"])
            .args(["--pidfile", "/run/lab/turnserver.pid"])
            .args(["--log-file", "stdout", "--simple-log"])
            .stdin(Stdio::null())
            .stdout(log)
            .spawn()
            .map_err(|e| format!("turnserver: {e}"))?;
        let mut server = Self(child);
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(20) {
            let words = "netns exec servidor ss -Hln sport = :3478 or sport = :443";
            let open = call("ip", &words.split(' ').collect::<Vec<_>>(), "")?;
            let has = |kind: &str| open.lines().any(|l| l.starts_with(kind));
            if has("udp") && open.contains(":3478 ") && open.contains(":443 ") {
                return Ok(server);
            }
            if let Ok(Some(status)) = server.0.try_wait() {
                return Err(format!(
                    "o servidor TURN terminou: {status}\n{}",
                    log_tail()
                ));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Err(format!(
            "o servidor TURN não abriu as portas\n{}",
            log_tail()
        ))
    }

    /// Espera o servidor ficar sem nenhuma reserva. Ele solta cada uma um segundo depois de confirmar que ela foi
    /// devolvida. As que ninguém devolve ficam dez minutos.
    pub fn vacant(&self) -> Result<(), String> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            // As portas que ele reserva começam na 49152.
            let words = "netns exec servidor ss -Huan sport >= :49152";
            let open = call("ip", &words.split(' ').collect::<Vec<_>>(), "")?;
            if open.trim().is_empty() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Err("uma reserva ficou para trás".into())
    }

    /// Mata o processo, sem despedida.
    pub fn kill(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.kill();
    }
}

/// O fim do que o servidor escreveu. Só há endereços do laboratório nele.
pub fn log_tail() -> String {
    let text = fs::read_to_string("/run/lab/servidor.log").unwrap_or_default();
    let lines: Vec<_> = text.lines().collect();
    lines[lines.len().saturating_sub(40)..].join("\n")
}
