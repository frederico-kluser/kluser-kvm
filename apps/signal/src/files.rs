//! Os dois arquivos do sinalizador, os únicos que ele grava:
//!
//! - `registro.json`: instalações admitidas, pares permitidos e a chave de ligar o relay;
//! - `uso-do-relay.json`: quantas credenciais foram pedidas no mês.
//!
//! Nenhum dos dois tem acesso, mensagem, endereço de rede ou horário.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use data_encoding::HEXLOWER;
use kkvm_identity::{PeerId, is_valid};
use kkvm_pairing::clean_nickname;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::hub::{Admission, Usage};

const REGISTRY: &str = "registro.json";
const LOCK: &str = "registro.trava";
const USAGE: &str = "uso-do-relay.json";
const MAX_FILE: u64 = 1024 * 1024;

/// Máximo de instalações registradas.
pub const MAX_INSTALLATIONS: usize = 256;
/// Máximo de pares permitidos.
pub const MAX_PAIRS: usize = 2048;

/// Falha dos arquivos do sinalizador, ou de uma mudança pedida.
#[derive(Debug)]
pub enum FileError {
    /// Leitura ou gravação.
    Io(std::io::Error),
    /// O arquivo existe e não tem o formato esperado. Nada é apagado.
    Corrupted(&'static str),
    /// Mudança recusada, com o motivo para quem administra.
    Refused(String),
}

impl std::fmt::Display for FileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(_) => f.write_str("Não foi possível ler ou gravar a pasta do sinalizador."),
            Self::Corrupted(name) => write!(f, "O arquivo {name} está danificado."),
            Self::Refused(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for FileError {}

impl From<std::io::Error> for FileError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

fn refused<T>(why: impl Into<String>) -> Result<T, FileError> {
    Err(FileError::Refused(why.into()))
}

/// Quem administra registra e permite. O sinalizador só lê.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registry {
    names: BTreeMap<PeerId, String>,
    pairs: BTreeSet<(PeerId, PeerId)>,
    relay: bool,
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            names: BTreeMap::new(),
            pairs: BTreeSet::new(),
            relay: true,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RegistryFile {
    version: u8,
    installations: Vec<Row>,
    pairs: Vec<[String; 2]>,
    relay: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    key: String,
    name: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct UsageFile {
    month: u32,
    issued: u32,
}

/// Chave pública em hexadecimal.
pub fn parse_key(text: &str) -> Option<PeerId> {
    let bytes = HEXLOWER.decode(text.to_ascii_lowercase().as_bytes()).ok()?;
    bytes.try_into().ok().filter(is_valid)
}

impl Registry {
    fn from_file(file: RegistryFile) -> Option<Self> {
        let mut registry = Self {
            relay: file.relay,
            ..Self::default()
        };
        for row in file.installations {
            let name = clean_nickname(&row.name)?;
            registry.names.insert(parse_key(&row.key)?, name);
        }
        for [a, b] in file.pairs {
            let (a, b) = (parse_key(&a)?, parse_key(&b)?);
            registry.pairs.insert((a.min(b), a.max(b)));
        }
        (file.version == 1).then_some(registry)
    }

    fn to_file(&self) -> RegistryFile {
        let row = |(key, name): (&PeerId, &String)| Row {
            key: HEXLOWER.encode(key),
            name: name.clone(),
        };
        let pair = |(a, b): &(PeerId, PeerId)| [HEXLOWER.encode(a), HEXLOWER.encode(b)];
        RegistryFile {
            version: 1,
            installations: self.names.iter().map(row).collect(),
            pairs: self.pairs.iter().map(pair).collect(),
            relay: self.relay,
        }
    }

    /// Registra uma instalação, ou muda o nome dela.
    pub fn register(&mut self, id: PeerId, name: &str) -> Result<(), FileError> {
        let Some(name) = clean_nickname(name) else {
            return refused("Escolha um nome que possa ser lido.");
        };
        // O nome pode vir da ficha do outro computador, e não pode se passar pela chave de um terceiro.
        if key_prefix(&name).is_some() {
            return refused("Escolha um nome que não pareça uma chave.");
        }
        let taken = |(other, n): (&PeerId, &String)| *other != id && same_name(n, &name);
        if self.names.iter().any(taken) {
            return refused(format!("Já existe outro computador chamado {name}."));
        }
        if self.names.len() >= MAX_INSTALLATIONS && !self.names.contains_key(&id) {
            return refused("O limite de computadores registrados foi atingido.");
        }
        self.names.insert(id, name);
        Ok(())
    }

    /// Permite que duas instalações se encontrem. `false` se já era permitido.
    pub fn allow(&mut self, a: PeerId, b: PeerId) -> Result<bool, FileError> {
        if a == b {
            return refused("Escolha dois computadores diferentes.");
        }
        if self.pairs.len() >= MAX_PAIRS {
            return refused("O limite de pares permitidos foi atingido.");
        }
        Ok(self.pairs.insert((a.min(b), a.max(b))))
    }

    /// Desfaz a permissão entre duas instalações. `false` se não havia.
    pub fn separate(&mut self, a: PeerId, b: PeerId) -> bool {
        self.pairs.remove(&(a.min(b), a.max(b)))
    }

    /// Remove uma instalação e tudo o que ela podia.
    pub fn remove(&mut self, id: &PeerId) {
        self.names.remove(id);
        self.pairs.retain(|(a, b)| a != id && b != id);
    }

    /// Liga ou desliga novas credenciais de relay.
    pub fn set_relay(&mut self, enabled: bool) {
        self.relay = enabled;
    }

    /// Se novas credenciais de relay podem ser emitidas.
    pub fn relay(&self) -> bool {
        self.relay
    }

    /// Instalação pelo nome, pela chave ou pelo começo dela.
    pub fn find(&self, text: &str) -> Result<PeerId, FileError> {
        let text = text.trim();
        if let Some((id, _)) = self.names.iter().find(|(_, name)| same_name(name, text)) {
            return Ok(*id);
        }
        let prefix = key_prefix(text);
        let starts = |id: &&PeerId| {
            let key = HEXLOWER.encode(*id);
            prefix.as_deref().is_some_and(|p| key.starts_with(p))
        };
        let mut found = self.names.keys().filter(starts);
        match (found.next(), found.next()) {
            (Some(id), None) => Ok(*id),
            (Some(_), Some(_)) => {
                refused("Mais de um computador começa assim. Use a chave inteira.")
            }
            _ => refused("Computador não registrado. Veja a lista com `listar`."),
        }
    }

    /// Instalações, com o nome dado por quem administra.
    pub fn installations(&self) -> impl Iterator<Item = (&PeerId, &str)> {
        self.names.iter().map(|(id, name)| (id, name.as_str()))
    }

    /// Pares permitidos com `id`.
    pub fn partners(&self, id: &PeerId) -> impl Iterator<Item = PeerId> {
        self.pairs.iter().filter_map(move |(a, b)| match id {
            id if id == a => Some(*b),
            id if id == b => Some(*a),
            _ => None,
        })
    }

    /// O que o servidor precisa saber. Os nomes ficam de fora.
    pub fn admission(&self) -> Admission {
        let mut admission = Admission {
            relay: self.relay,
            ..Admission::default()
        };
        for id in self.names.keys() {
            admission.admit(*id);
        }
        for (a, b) in &self.pairs {
            admission.allow(*a, *b);
        }
        admission
    }
}

fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Começo de uma chave: ao menos oito dígitos hexadecimais. Aceita a forma curta que o programa
/// mostra, `AB12-CD34`.
fn key_prefix(text: &str) -> Option<String> {
    let digits = text.replace('-', "").to_ascii_lowercase();
    let hex = digits.bytes().all(|b| b.is_ascii_hexdigit());
    (digits.len() >= 8 && hex).then_some(digits)
}

/// Pasta do sinalizador.
#[derive(Clone, Debug)]
pub struct Folder(PathBuf);

impl Folder {
    /// Abre a pasta, criando-a só para a conta atual se não existir.
    pub fn open(path: &Path) -> Result<Self, FileError> {
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(path)?;
        Ok(Self(path.to_owned()))
    }

    /// Lê o registro. Sem arquivo, ninguém está registrado.
    pub fn registry(&self) -> Result<Registry, FileError> {
        let Some(file) = self.read(REGISTRY)? else {
            return Ok(Registry::default());
        };
        Registry::from_file(file).ok_or(FileError::Corrupted(REGISTRY))
    }

    /// Muda o registro. Uma trava impede que dois comandos ao mesmo tempo percam uma das mudanças.
    pub fn edit<T>(
        &self,
        change: impl FnOnce(&mut Registry) -> Result<T, FileError>,
    ) -> Result<T, FileError> {
        let lock = private_file(&self.0.join(LOCK))?;
        lock.lock()?;
        let mut registry = self.registry()?;
        let result = change(&mut registry)?;
        self.replace(REGISTRY, &registry.to_file())?;
        Ok(result)
    }

    /// Credenciais de relay já pedidas.
    pub fn usage(&self) -> Result<Usage, FileError> {
        let file: Option<UsageFile> = self.read(USAGE)?;
        Ok(file.map_or(Usage::default(), |f| Usage {
            month: f.month,
            issued: f.issued,
        }))
    }

    /// Grava as credenciais de relay já pedidas.
    pub fn set_usage(&self, usage: Usage) -> Result<(), FileError> {
        let Usage { month, issued } = usage;
        self.replace(USAGE, &UsageFile { month, issued })
    }

    fn read<T: DeserializeOwned>(&self, name: &'static str) -> Result<Option<T>, FileError> {
        let file = match std::fs::File::open(self.0.join(name)) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let mut text = String::new();
        file.take(MAX_FILE).read_to_string(&mut text)?;
        let parsed = serde_json::from_str(&text);
        parsed.map(Some).map_err(|_| FileError::Corrupted(name))
    }

    /// Grava ao lado e troca de uma vez: uma queda no meio não deixa o arquivo pela metade.
    fn replace(&self, name: &str, content: &impl Serialize) -> Result<(), FileError> {
        let text = serde_json::to_string_pretty(content).map_err(std::io::Error::from)?;
        let partial = self.0.join(name).with_extension("parcial");
        let mut file = private_file(&partial)?;
        file.set_len(0)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&partial, self.0.join(name))?;
        Ok(())
    }
}

/// Abre um arquivo que só a conta atual lê, criando-o se preciso.
fn private_file(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(path)?;
    // O modo acima só vale para arquivo novo.
    #[cfg(unix)]
    file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    Ok(file)
}
