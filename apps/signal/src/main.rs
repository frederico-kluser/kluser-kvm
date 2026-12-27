//! Linha de comando do sinalizador.
//!
//! O que ele escreve enquanto atende são frases fixas e contagens. Nomes e chaves só aparecem nos
//! comandos de administração, no terminal de quem os digitou.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use data_encoding::HEXLOWER;
use kkvm_identity::PeerId;
use kkvm_identity::envelope::open_from_anyone;
use kkvm_pairing::{Card, card_from_text, short_id};
use kkvm_signal::files::{Folder, Registry, parse_key};
use kkvm_signal::relay::{Cloudflare, ServiceKey};
use kkvm_signal::service::{RelaySetup, Service, Settings};
use kkvm_signal::{DEFAULT_PORT, Listener, serve};
use zeroize::Zeroizing;

const HELP: &str = "\
Sinalizador privado do Kluser KVM. Só escuta em 127.0.0.1.

Administração:
  registrar <ficha ou chave> [--nome <nome>]   admite um computador
  permitir <computador> <computador>           deixa os dois se encontrarem
  revogar <computador> [<computador>]          retira um computador, ou só a permissão entre dois
  listar                                       mostra computadores, permissões e uso do relay
  relay ligar|desligar                         libera ou suspende novas credenciais de relay

Serviço:
  servir --origem https://kvm.example.com
      --porta <número>              padrão: 19445
      --stun <endereço>|nenhum      padrão: stun:stun.cloudflare.com:3478
      --turn-id <identificador>     chave TURN da Cloudflare; sem ela não há relay
      --turn-chave <arquivo>        segredo da chave, ou a variável KLUSER_KVM_TURN_CHAVE
      --turn-por-mes <número>       padrão: 200 credenciais, somando todos
      --turn-por-dia <número>       padrão: 20 credenciais por computador

Em todos:
  --pasta <pasta>     onde ficam o registro e o uso do relay, ou a variável KLUSER_KVM_SINAL_PASTA

Um computador é indicado pelo nome, pela chave ou pelo começo dela. Mudanças valem em até um segundo,
sem reiniciar. Uma revogação encerra as sessões em curso.";

const DEFAULT_STUN: &str = "stun:stun.cloudflare.com:3478";
const SUMMARY_EVERY: Duration = Duration::from_secs(60);

fn main() -> ExitCode {
    // A mensagem de uma falha pode carregar o valor que a causou. Só o lugar no código é mostrado.
    std::panic::set_hook(Box::new(|info| {
        let place = info.location().map_or(("?", 0), |l| (l.file(), l.line()));
        eprintln!("falha interna em {}:{}", place.0, place.1);
    }));
    match run() {
        Ok(text) => {
            if !text.is_empty() {
                println!("{text}");
            }
            ExitCode::SUCCESS
        }
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}

type Failure = Box<dyn std::error::Error>;

/// Palavras soltas e opções `--nome valor`.
struct Args {
    words: Vec<String>,
    options: BTreeMap<String, String>,
}

impl Args {
    fn read(raw: impl Iterator<Item = std::ffi::OsString>) -> Result<Self, Failure> {
        let mut args = Self {
            words: Vec::new(),
            options: BTreeMap::new(),
        };
        let mut raw = raw.map(|a| a.into_string().map_err(|_| "Argumento ilegível."));
        while let Some(word) = raw.next() {
            let word = word?;
            let Some(option) = word.strip_prefix("--") else {
                args.words.push(word);
                continue;
            };
            let (name, value) = match option.split_once('=') {
                Some((name, value)) => (name.to_owned(), value.to_owned()),
                None => {
                    let value = raw
                        .next()
                        .ok_or_else(|| format!("Falta o valor de {word}."))?;
                    (option.to_owned(), value?)
                }
            };
            if args.options.insert(name, value).is_some() {
                return Err(format!("{word} aparece duas vezes.").into());
            }
        }
        Ok(args)
    }

    fn take(&mut self, name: &str) -> Option<String> {
        self.options.remove(name)
    }

    fn number<T: std::str::FromStr>(&mut self, name: &str, default: T) -> Result<T, Failure> {
        let Some(text) = self.take(name) else {
            return Ok(default);
        };
        text.parse()
            .map_err(|_| format!("--{name} precisa ser um número válido.").into())
    }

    fn finish(self) -> Result<(), Failure> {
        match self.options.into_keys().next() {
            Some(name) => Err(format!("Opção desconhecida aqui: --{name}.").into()),
            None => Ok(()),
        }
    }
}

fn run() -> Result<String, Failure> {
    let raw: Vec<_> = std::env::args_os().skip(1).collect();
    if raw.is_empty() || raw.iter().any(|a| a == "--ajuda" || a == "--help") {
        return Ok(HELP.into());
    }
    let mut args = Args::read(raw.into_iter())?;
    let folder = match args.take("pasta") {
        Some(path) => PathBuf::from(path),
        None => default_folder()?,
    };
    let folder = Folder::open(&folder)?;
    let words = std::mem::take(&mut args.words);
    let words: Vec<_> = words.iter().map(String::as_str).collect();
    match words[..] {
        ["registrar", who] => {
            let name = args.take("nome");
            args.finish()?;
            register(&folder, who, name)
        }
        ["permitir", a, b] => {
            args.finish()?;
            let new = folder.edit(|registry| {
                let (a, b) = (registry.find(a)?, registry.find(b)?);
                registry.allow(a, b)
            })?;
            Ok(if new {
                "Permitido. Cada pessoa ainda decide quem aceita, em cada sessão.".into()
            } else {
                "Os dois já podiam se encontrar.".into()
            })
        }
        ["revogar", who] => {
            args.finish()?;
            folder.edit(|registry| {
                let id = registry.find(who)?;
                registry.remove(&id);
                Ok(())
            })?;
            Ok("Computador retirado. Sessões com ele acabam em até um segundo.".into())
        }
        ["revogar", a, b] => {
            args.finish()?;
            let had = folder.edit(|registry| {
                let (a, b) = (registry.find(a)?, registry.find(b)?);
                Ok(registry.separate(a, b))
            })?;
            Ok(if had {
                "Permissão retirada. A sessão entre os dois acaba em até um segundo.".into()
            } else {
                "Os dois já não podiam se encontrar.".into()
            })
        }
        ["listar"] => {
            args.finish()?;
            list(&folder)
        }
        ["relay", state @ ("ligar" | "desligar")] => {
            args.finish()?;
            folder.edit(|registry| {
                registry.set_relay(state == "ligar");
                Ok(())
            })?;
            Ok(if state == "ligar" {
                "Relay ligado.".into()
            } else {
                "Relay desligado: nenhuma credencial nova. Conexões diretas e na rede local seguem \
                 iguais."
                    .into()
            })
        }
        ["servir"] => serve_here(folder, args),
        _ => Err("Comando desconhecido. Veja os comandos com --ajuda.".into()),
    }
}

fn default_folder() -> Result<PathBuf, Failure> {
    let variable = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    if let Some(folder) = variable("KLUSER_KVM_SINAL_PASTA") {
        return Ok(folder.into());
    }
    let base = if cfg!(windows) {
        "LOCALAPPDATA"
    } else {
        "HOME"
    };
    let base = variable(base).ok_or("Informe onde guardar o registro, com --pasta.")?;
    let name = if cfg!(windows) {
        "kluser-kvm-signal"
    } else {
        ".kluser-kvm-signal"
    };
    Ok(PathBuf::from(base).join(name))
}

/// Chave e nome sugerido, a partir de uma ficha de pareamento ou da chave em hexadecimal.
fn installation(text: &str) -> Result<(PeerId, Option<String>), Failure> {
    if let Some(id) = parse_key(text) {
        return Ok((id, None));
    }
    let envelope = card_from_text(text).map_err(
        |_| "Informe a ficha do computador (kluserkvm1:…) ou a chave dele, com 64 dígitos.",
    )?;
    // O prazo da ficha protege o pareamento, que compara números nas duas telas. Aqui só interessa a
    // chave, e a assinatura prova que ela foi copiada inteira.
    let (id, card) = open_from_anyone::<Card>(&envelope).map_err(|_| "A ficha está danificada.")?;
    Ok((id, Some(card.nickname)))
}

fn register(folder: &Folder, who: &str, name: Option<String>) -> Result<String, Failure> {
    let (id, suggested) = installation(who)?;
    let name = name
        .or(suggested)
        .ok_or("Dê um nome ao computador, com --nome.")?;
    folder.edit(|registry| registry.register(id, &name))?;
    let shown = folder.registry()?;
    let shown = shown.installations().find(|(other, _)| **other == id);
    let shown = shown.map_or(name.as_str(), |(_, name)| name);
    Ok(format!("Registrado: {shown} ({}).", short_id(&id)))
}

fn list(folder: &Folder) -> Result<String, Failure> {
    let (registry, usage): (Registry, _) = (folder.registry()?, folder.usage()?);
    let names: BTreeMap<_, _> = registry.installations().collect();
    let mut lines = Vec::new();
    for (id, name) in &names {
        let partners = registry.partners(id);
        let partners: Vec<_> = partners.filter_map(|p| names.get(&p).copied()).collect();
        let partners = if partners.is_empty() {
            "ninguém".into()
        } else {
            partners.join(", ")
        };
        let key = HEXLOWER.encode(*id);
        lines.push(format!(
            "{name} ({})\n  chave: {key}\n  encontra: {partners}",
            short_id(id)
        ));
    }
    if lines.is_empty() {
        lines.push("Nenhum computador registrado.".into());
    }
    let state = if registry.relay() {
        "ligado"
    } else {
        "desligado"
    };
    let month = format!("{:04}-{:02}", usage.month / 100, usage.month % 100);
    lines.push(match usage.issued {
        0 => format!("Relay {state}. Nenhuma credencial pedida."),
        n => format!("Relay {state}. Credenciais pedidas em {month}: {n}."),
    });
    Ok(lines.join("\n"))
}

/// Origem como o cliente a escreve: esquema e host, com a porta só quando ela não é a do esquema.
fn origin(text: &str) -> Result<String, Failure> {
    let wrong = "--origem precisa ser só o endereço, como https://kvm.example.com.";
    let url = reqwest::Url::parse(text).map_err(|_| wrong)?;
    let secure = url.scheme() == "https";
    let local = url.scheme() == "http" && url.host_str() == Some("127.0.0.1");
    let origin = url.origin().ascii_serialization();
    if !(secure || local) || text.trim_end_matches('/') != origin {
        return Err(wrong.into());
    }
    Ok(origin)
}

fn relay_setup(args: &mut Args) -> Result<Option<RelaySetup>, Failure> {
    let variable = |name| std::env::var(name).ok().filter(|v| !v.is_empty());
    let id = args
        .take("turn-id")
        .or_else(|| variable("KLUSER_KVM_TURN_ID"));
    let file = args.take("turn-chave").map(|p| ServiceKey::File(p.into()));
    let memory =
        || variable("KLUSER_KVM_TURN_CHAVE").map(|k| ServiceKey::Memory(Zeroizing::new(k)));
    let per_month = args.number("turn-por-mes", 200)?;
    let per_day = args.number("turn-por-dia", 20)?;
    match (id, file.or_else(memory)) {
        (None, None) => Ok(None),
        (Some(id), Some(key)) => Ok(Some(RelaySetup {
            provider: Arc::new(Cloudflare::new(&id, key)?),
            per_month,
            per_day,
        })),
        _ => Err("O relay precisa das duas coisas: --turn-id e o segredo da chave.".into()),
    }
}

fn serve_here(folder: Folder, mut args: Args) -> Result<String, Failure> {
    let origin = args
        .take("origem")
        .ok_or("Informe --origem com o endereço que os computadores usam.")?;
    let origin = self::origin(&origin)?;
    let port = args.number("porta", DEFAULT_PORT)?;
    let stun = match args.take("stun").as_deref() {
        None => vec![DEFAULT_STUN.into()],
        Some("nenhum") => Vec::new(),
        Some(url) if url.starts_with("stun:") => vec![url.into()],
        Some(_) => return Err("--stun precisa ser stun:<host>:<porta> ou nenhum.".into()),
    };
    let relay = relay_setup(&mut args)?;
    args.finish()?;
    let service = Service::new(Settings {
        origin,
        folder,
        stun,
        relay,
    })?;
    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let listener = Listener::bind(port)
            .await
            .map_err(|_| format!("A porta {port} de 127.0.0.1 já está em uso."))?;
        println!(
            "Sinalizador em 127.0.0.1:{}, só neste computador.",
            listener.port()?
        );
        let reports = tokio::spawn(report(service.clone()));
        serve(listener, service.clone(), stop_signal()).await;
        reports.abort();
        println!("fim {}", service.summary());
        Ok(String::new())
    })
}

/// Escreve as contagens quando algo muda, no máximo uma vez por minuto.
async fn report(service: Arc<Service>) {
    let (mut last, mut warned) = (String::new(), false);
    loop {
        tokio::time::sleep(SUMMARY_EVERY).await;
        let summary = service.summary();
        if summary != last {
            println!("{summary}");
            last = summary;
        }
        let (issued, limit) = service.relay_usage();
        let high = limit > 0 && u64::from(issued) * 10 >= u64::from(limit) * 8;
        if high && !warned {
            println!("aviso: 80% das credenciais de relay do mês já foram usadas");
        }
        warned = high;
    }
}

async fn stop_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = terminate.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
