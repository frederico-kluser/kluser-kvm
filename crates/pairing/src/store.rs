use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use data_encoding::HEXLOWER;
use kkvm_identity::{PeerId, is_valid};
use serde::{Deserialize, Serialize};

use crate::clean_nickname;

/// Computador confiável. A confiança é na chave; o resto é conveniência.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    /// Chave pública.
    pub id: PeerId,
    /// Apelido mostrado aqui.
    pub nickname: String,
    /// Último endereço local conhecido.
    pub hint: Option<SocketAddr>,
    /// Quando foi pareado, em segundos desde 1970.
    pub paired_at: u64,
}

/// Falha do registro de pares.
#[derive(Debug)]
pub enum StoreError {
    /// Leitura ou gravação.
    Io(std::io::Error),
    /// O arquivo existe e não é um registro válido. Nada é apagado.
    Corrupted,
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(_) => f.write_str("Não foi possível ler ou gravar a lista de computadores."),
            Self::Corrupted => f.write_str("A lista de computadores está danificada."),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<std::io::Error> for StoreError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u8,
    /// Instalação a que a lista pertence. Trocar a identidade invalida a lista inteira.
    owner: String,
    peers: Vec<Row>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    key: String,
    nickname: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hint: Option<SocketAddr>,
    paired_at: u64,
}

/// Lista de computadores confiáveis, presa à identidade desta instalação.
#[derive(Debug)]
pub struct TrustStore {
    owner: PeerId,
    path: Option<PathBuf>,
    peers: Vec<Peer>,
}

impl TrustStore {
    /// Lista só em memória, para identidade temporária e testes.
    pub fn in_memory(owner: PeerId) -> Self {
        Self {
            owner,
            path: None,
            peers: Vec::new(),
        }
    }

    /// Abre a lista de um arquivo. Arquivo ausente é lista vazia; lista de outra identidade também.
    pub fn open(path: &Path, owner: PeerId) -> Result<Self, StoreError> {
        let mut store = Self::in_memory(owner);
        store.path = Some(path.to_owned());
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(store),
            Err(error) => return Err(error.into()),
        };
        let file: File = serde_json::from_str(&text).map_err(|_| StoreError::Corrupted)?;
        if file.version != 1 {
            return Err(StoreError::Corrupted);
        }
        if file.owner != HEXLOWER.encode(&owner) {
            return Ok(store);
        }
        for row in file.peers {
            let id: PeerId = HEXLOWER
                .decode(row.key.as_bytes())
                .ok()
                .and_then(|b| b.try_into().ok())
                .filter(is_valid)
                .ok_or(StoreError::Corrupted)?;
            store.peers.push(Peer {
                id,
                nickname: clean_nickname(&row.nickname).ok_or(StoreError::Corrupted)?,
                hint: row.hint,
                paired_at: row.paired_at,
            });
        }
        Ok(store)
    }

    /// Par confiável com esta chave.
    pub fn get(&self, id: &PeerId) -> Option<&Peer> {
        self.peers.iter().find(|p| p.id == *id)
    }

    /// Todos os pares.
    pub fn iter(&self) -> impl Iterator<Item = &Peer> {
        self.peers.iter()
    }

    /// Se outra chave já usa este apelido. A interface avisa, e nenhum dos dois é substituído.
    pub fn name_taken(&self, nickname: &str, except: &PeerId) -> bool {
        self.peers
            .iter()
            .any(|p| p.id != *except && p.nickname.eq_ignore_ascii_case(nickname))
    }

    /// Acrescenta um par, ou atualiza o de mesma chave.
    pub fn add(&mut self, peer: Peer) -> Result<(), StoreError> {
        self.change(|peers| {
            match peers.iter_mut().find(|p| p.id == peer.id) {
                Some(known) => *known = peer,
                None => peers.push(peer),
            }
            true
        })
        .map(drop)
    }

    /// Esquece um par. Quem usa a lista encerra também a sessão em andamento com ele.
    pub fn forget(&mut self, id: &PeerId) -> Result<bool, StoreError> {
        self.change(|peers| {
            let before = peers.len();
            peers.retain(|p| p.id != *id);
            peers.len() != before
        })
    }

    /// Guarda o último endereço em que o par foi encontrado.
    pub fn set_hint(&mut self, id: &PeerId, hint: SocketAddr) -> Result<bool, StoreError> {
        self.change(|peers| match peers.iter_mut().find(|p| p.id == *id) {
            Some(peer) if peer.hint != Some(hint) => {
                peer.hint = Some(hint);
                true
            }
            _ => false,
        })
    }

    /// Aplica uma mudança só se ela puder ser gravada, para memória e disco não divergirem.
    fn change(&mut self, edit: impl FnOnce(&mut Vec<Peer>) -> bool) -> Result<bool, StoreError> {
        let mut peers = self.peers.clone();
        if !edit(&mut peers) {
            return Ok(false);
        }
        if let Some(path) = &self.path {
            save(path, &self.owner, &peers)?;
        }
        self.peers = peers;
        Ok(true)
    }
}

fn save(path: &Path, owner: &PeerId, peers: &[Peer]) -> Result<(), StoreError> {
    let file = File {
        version: 1,
        owner: HEXLOWER.encode(owner),
        peers: peers
            .iter()
            .map(|p| Row {
                key: HEXLOWER.encode(&p.id),
                nickname: p.nickname.clone(),
                hint: p.hint,
                paired_at: p.paired_at,
            })
            .collect(),
    };
    let text = serde_json::to_string_pretty(&file).map_err(|_| StoreError::Corrupted)?;
    Ok(replace_file(path, &text)?)
}

/// Troca o conteúdo de um arquivo de uma vez, só legível por esta conta. Uma queda no meio não o deixa pela
/// metade.
pub fn replace_file(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let partial = path.with_extension("parcial");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut out = options.open(&partial)?;
    out.write_all(text.as_bytes())?;
    out.sync_all()?;
    drop(out);
    std::fs::rename(&partial, path)
}
