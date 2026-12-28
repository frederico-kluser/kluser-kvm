//! Sinalizador do ensaio com coturn na rede isolada de `ci/instalado.sh`.
//! Só muda quem fornece a credencial. Não faz parte da instalação.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use kkvm_signal::counters::Count;
use kkvm_signal::files::Folder;
use kkvm_signal::relay::{Credential, Pending, RelayFailure, RelayProvider};
use kkvm_signal::service::{RelaySetup, Service, Settings};
use kkvm_signal::{DEFAULT_PORT, Listener, serve};
use zeroize::Zeroizing;

struct PrivateTurn(Mutex<Vec<Credential>>);

impl RelayProvider for PrivateTurn {
    fn issue(&self, _: Duration) -> Pending<Result<Credential, RelayFailure>> {
        let item = self.0.lock().unwrap().pop();
        Box::pin(async move { item.ok_or(RelayFailure::Unavailable) })
    }

    // O coturn privado da sessão é destruído junto com as duas credenciais.
    fn revoke(&self, _: &str) -> Pending<Result<(), RelayFailure>> {
        Box::pin(async { Ok(()) })
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let home = std::env::current_dir()?;
    if std::env::var("KKVM_VM_DESCARTAVEL").as_deref() != Ok("1") || !home.join("privado").is_file()
    {
        return Err("requer a bancada descartável do DEB".into());
    }
    let origin = std::env::args().nth(1).ok_or("falta a origem")?;
    let port = origin
        .strip_prefix("https://192.0.2.2:")
        .ok_or("fora do laboratório")?;
    let _: u16 = port.parse()?;
    let config = Zeroizing::new(std::fs::read_to_string(home.join("turn.conf"))?);
    let mut accounts = Vec::new();
    for line in config.lines().filter_map(|l| l.strip_prefix("user=")) {
        let (username, password) = line.split_once(':').ok_or("conta de ensaio incompleta")?;
        accounts.push(Credential {
            urls: vec!["turn:192.0.2.2:3478?transport=udp".to_owned()],
            username: username.to_owned(),
            password: password.to_owned(),
        });
    }
    assert_eq!(accounts.len(), 2);
    let service = Service::new(Settings {
        origin,
        folder: Folder::open(&home.join("registro"))?,
        stun: Vec::new(),
        relay: Some(RelaySetup {
            provider: Arc::new(PrivateTurn(Mutex::new(accounts))),
            per_month: 2,
            per_day: 2,
        }),
    })?;
    let listener = Listener::bind(DEFAULT_PORT).await?;
    // Quando as duas janelas terminam, a bancada fecha o pipe.
    serve(listener, service.clone(), async {
        tokio::task::spawn_blocking(|| std::io::stdin().read_line(&mut String::new()))
            .await
            .unwrap()
            .unwrap();
    })
    .await;
    assert_eq!(service.counters.get(Count::RelayIssued), 2);
    assert_eq!(service.counters.get(Count::RelayFailed), 0);
    Ok(())
}
