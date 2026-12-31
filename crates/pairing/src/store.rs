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

/// Permissão explícita para aceitar o controle deste par na rede local.
/// A ausência de permissão exige confirmação. Nunca se aplica à internet.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct LanGrant {
    /// Teclado e mouse foram autorizados separadamente.
    pub input: bool,
    /// UUID do único monitor autorizado. Sem ele, permite apenas teclado e mouse.
    pub monitor: Option<[u8; 16]>,
}

impl std::fmt::Debug for LanGrant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LanGrant")
            .field("input", &self.input)
            .field("video", &self.monitor.is_some())
            .finish()
    }
}

impl LanGrant {
    fn valid(self) -> bool {
        (self.input || self.monitor.is_some())
            && self
                .monitor
                .is_none_or(|id| id != [0; 16] && id != [255; 16])
    }
}

/// Falha do registro de pares.
#[derive(Debug)]
pub enum StoreError {
    /// Leitura ou gravação.
    Io(std::io::Error),
    /// O arquivo existe e não é um registro válido. Nada é apagado.
    Corrupted,
    /// Tentativa de autorizar um monitor sem identidade.
    InvalidMonitor,
    /// A instalação bloqueou o acesso localmente, mas ainda precisa gravar a revogação.
    RevocationPending,
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(_) => f.write_str("Não foi possível ler ou gravar a lista de computadores."),
            Self::Corrupted => f.write_str("A lista de computadores está danificada."),
            Self::InvalidMonitor => f.write_str("Escolha um monitor com identificação válida."),
            Self::RevocationPending => f.write_str(
                "Acesso bloqueado nesta execução. Não foi possível salvar a revogação. Tente novamente antes de fechar.",
            ),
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lan: Option<Permission>,
}

// Uma lista antiga não tem o campo. Nem um objeto vazio nem um UUID inválido
// podem ser interpretados como consentimento para o controle.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Permission {
    Input,
    Monitor([u8; 16]),
    ScreenOnly([u8; 16]),
}

#[derive(Clone, Debug)]
struct Entry {
    peer: Peer,
    grant: Option<LanGrant>,
}

/// Lista de computadores confiáveis, presa à identidade desta instalação.
#[derive(Debug)]
pub struct TrustStore {
    owner: PeerId,
    path: Option<PathBuf>,
    peers: Vec<Entry>,
    pending_revocation: bool,
}

impl TrustStore {
    /// Lista só em memória, para identidade temporária e testes.
    pub fn in_memory(owner: PeerId) -> Self {
        Self {
            owner,
            path: None,
            peers: Vec::new(),
            pending_revocation: false,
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
            let grant = row.lan.map(|permission| LanGrant {
                input: !matches!(permission, Permission::ScreenOnly(_)),
                monitor: match permission {
                    Permission::Input => None,
                    Permission::Monitor(uuid) | Permission::ScreenOnly(uuid) => Some(uuid),
                },
            });
            if id == owner || store.get(&id).is_some() || grant.is_some_and(|g| !g.valid()) {
                return Err(StoreError::Corrupted);
            }
            let peer = Peer {
                id,
                nickname: clean_nickname(&row.nickname).ok_or(StoreError::Corrupted)?,
                hint: row.hint,
                paired_at: row.paired_at,
            };
            store.peers.push(Entry { peer, grant });
        }
        Ok(store)
    }

    /// Par confiável com esta chave.
    pub fn get(&self, id: &PeerId) -> Option<&Peer> {
        self.iter().find(|p| p.id == *id)
    }

    /// Todos os pares.
    pub fn iter(&self) -> impl Iterator<Item = &Peer> {
        self.peers.iter().map(|entry| &entry.peer)
    }

    /// Se outra chave já usa este apelido. A interface avisa, e nenhum dos dois é substituído.
    pub fn name_taken(&self, nickname: &str, except: &PeerId) -> bool {
        self.iter()
            .any(|p| p.id != *except && p.nickname.eq_ignore_ascii_case(nickname))
    }

    /// Permissão local desta chave. O chamador deve autenticar o par na LAN.
    pub fn lan_grant(&self, id: &PeerId) -> Option<LanGrant> {
        self.peers.iter().find(|e| e.peer.id == *id)?.grant
    }

    /// Concede ou restringe o acesso de um par conhecido. `None` revoga tudo.
    /// A sessão em andamento deve ser encerrada pelo chamador ao revogar.
    pub fn set_lan_grant(
        &mut self,
        id: &PeerId,
        grant: Option<LanGrant>,
    ) -> Result<bool, StoreError> {
        if grant.is_some_and(|g| !g.valid()) {
            return Err(StoreError::InvalidMonitor);
        }
        let Some(index) = self.peers.iter().position(|e| e.peer.id == *id) else {
            return Ok(false);
        };
        let changed = self.peers[index].grant != grant;
        if changed {
            self.block(id);
        }
        let retry = self.pending_revocation && grant.is_none();
        self.change(|peers| {
            peers[index].grant = grant;
            changed || retry
        })
    }

    /// Acrescenta um par. Um novo pareamento sempre exige nova permissão.
    pub fn add(&mut self, peer: Peer) -> Result<(), StoreError> {
        if peer.id == self.owner || !is_valid(&peer.id) {
            return Err(StoreError::Corrupted);
        }
        self.block(&peer.id);
        self.change(|peers| {
            let entry = Entry { peer, grant: None };
            match peers.iter_mut().find(|e| e.peer.id == entry.peer.id) {
                Some(known) => *known = entry,
                None => peers.push(entry),
            }
            true
        })
        .map(drop)
    }

    /// Esquece um par. Quem usa a lista encerra também a sessão em andamento com ele.
    pub fn forget(&mut self, id: &PeerId) -> Result<bool, StoreError> {
        self.block(id);
        self.change(|peers| {
            let before = peers.len();
            peers.retain(|e| e.peer.id != *id);
            peers.len() != before
        })
    }

    /// Altera só o nome local, preservando o pareamento e a permissão.
    pub fn set_nickname(&mut self, id: &PeerId, nickname: &str) -> Result<bool, StoreError> {
        let Some(name) = clean_nickname(nickname) else {
            return Ok(false);
        };
        self.change(|peers| match peers.iter_mut().find(|e| e.peer.id == *id) {
            Some(entry) if entry.peer.nickname != name => {
                entry.peer.nickname = name;
                true
            }
            _ => false,
        })
    }

    /// Guarda o último endereço em que o par foi encontrado.
    pub fn set_hint(&mut self, id: &PeerId, hint: SocketAddr) -> Result<bool, StoreError> {
        self.change(|peers| match peers.iter_mut().find(|e| e.peer.id == *id) {
            Some(entry) if entry.peer.hint != Some(hint) => {
                entry.peer.hint = Some(hint);
                true
            }
            _ => false,
        })
    }

    // Revogar já impede novo acesso, mesmo que a gravação falhe. Uma segunda
    // revogação deve tentar salvar de novo, inclusive após a primeira falha.
    fn block(&mut self, id: &PeerId) {
        if let Some(entry) = self.peers.iter_mut().find(|e| e.peer.id == *id) {
            self.pending_revocation |= entry.grant.take().is_some();
        }
    }

    /// Só concede ou amplia acesso depois de salvar.
    fn change(&mut self, edit: impl FnOnce(&mut Vec<Entry>) -> bool) -> Result<bool, StoreError> {
        let mut peers = self.peers.clone();
        if !edit(&mut peers) {
            return Ok(false);
        }
        if let Some(path) = &self.path
            && let Err(error) = save(path, &self.owner, &peers)
        {
            return Err(if self.pending_revocation {
                StoreError::RevocationPending
            } else {
                error
            });
        }
        self.peers = peers;
        self.pending_revocation = false;
        Ok(true)
    }
}

fn save(path: &Path, owner: &PeerId, peers: &[Entry]) -> Result<(), StoreError> {
    let file = File {
        version: 1,
        owner: HEXLOWER.encode(owner),
        peers: peers
            .iter()
            .map(|entry| Row {
                key: HEXLOWER.encode(&entry.peer.id),
                nickname: entry.peer.nickname.clone(),
                hint: entry.peer.hint,
                paired_at: entry.peer.paired_at,
                lan: entry.grant.map(|grant| match grant.monitor {
                    Some(uuid) if !grant.input => Permission::ScreenOnly(uuid),
                    Some(uuid) => Permission::Monitor(uuid),
                    None => Permission::Input,
                }),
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
