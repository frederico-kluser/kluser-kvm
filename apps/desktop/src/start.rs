//! Do que está guardado no computador ao motor em funcionamento.

use std::error::Error;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use kkvm_engine::{Config, Engine, Installed, Notice, Settings};
use kkvm_identity::{Identity, OsVault};
use kkvm_pairing::{TrustStore, short_id};

use crate::folder::Folder;

/// Tempo para o sistema responder às consultas de permissão.
const PATIENCE: Duration = Duration::from_secs(15);

/// O processo que opera a entrada é instalado ao lado deste.
fn agent() -> std::io::Result<PathBuf> {
    let name = format!("kluser-kvm-agent{}", std::env::consts::EXE_SUFFIX);
    Ok(std::env::current_exe()?.with_file_name(name))
}

/// Configuração com a identidade e os pares desta instalação.
pub fn config(folder: &Folder) -> Result<Config, Box<dyn Error + Send + Sync>> {
    let kept = OsVault::open(folder.service()).and_then(|v| Identity::load_or_create(&v));
    // Sem cofre, o programa funciona até ser fechado, e a tela avisa. A chave nunca vai para um arquivo.
    let identity = kept.unwrap_or_else(|_| Identity::ephemeral());
    let peers = match identity.is_ephemeral() {
        true => TrustStore::in_memory(identity.id()),
        false => TrustStore::open(&folder.peers(), identity.id())?,
    };
    let mut settings = Settings::load(folder.settings());
    if settings.nickname == Settings::default().nickname {
        settings.set_nickname(&first_name(&identity));
    }
    let agent = Box::new(Installed(agent()?));
    Ok(Config::new(identity, peers, settings, agent))
}

/// Nome até a pessoa escolher outro. O nome do computador no sistema não é usado: costuma dizer de quem ele é.
fn first_name(identity: &Identity) -> String {
    let id = short_id(&identity.id());
    let group = id.split('-').next().unwrap_or_default();
    format!("{} {group}", Settings::default().nickname)
}

/// O que este computador consegue fazer, em texto. Não abre a pasta de dados nem a rede.
pub fn report() -> Result<String, Box<dyn Error>> {
    let identity = Identity::ephemeral();
    let peers = TrustStore::in_memory(identity.id());
    let launcher = Box::new(Installed(agent()?));
    let engine = Engine::start(Config::new(identity, peers, Settings::default(), launcher))?;
    let deadline = Instant::now() + PATIENCE;
    loop {
        let view = engine.view();
        if view.abilities.is_some() {
            return Ok(kkvm_ui::report(&view));
        }
        if let Some(Notice::Problem(failure)) = &view.notice {
            return Err(failure.to_string().into());
        }
        if Instant::now() >= deadline {
            return Err("O sistema não respondeu às consultas de permissão.".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn o_primeiro_nome_distingue_sem_dizer_de_quem_e() {
        let identity = Identity::from_seed(&[7; 32]);
        let name = first_name(&identity);
        assert_eq!(name, first_name(&identity));
        assert_ne!(name, first_name(&Identity::from_seed(&[8; 32])));
        assert!(name.starts_with("Computador "), "{name}");
        let mut settings = Settings::default();
        settings.set_nickname(&name);
        assert_eq!(settings.nickname, name);
    }
}
