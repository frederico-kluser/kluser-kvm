//! Pasta de dados: preferências, computadores pareados e a trava que impede dois programas ao mesmo tempo.

use std::fmt;
use std::fs::{DirBuilder, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

use kkvm_identity::{OsVault, sha256};

/// Pasta de dados em uso por este programa. A trava some com ele, mesmo que ele caia.
pub struct Folder {
    path: PathBuf,
    /// Nome no cofre do sistema.
    service: String,
    _lock: File,
}

/// Por que a pasta não pôde ser usada.
#[derive(Debug)]
pub enum FolderError {
    /// O sistema não diz onde guardar.
    Nowhere,
    /// Outro programa aberto usa a mesma pasta.
    InUse,
    /// Leitura ou gravação.
    Io(io::Error),
}

impl fmt::Display for FolderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Nowhere => f.write_str(
                "O sistema não informa onde guardar os dados. Use --dados com uma pasta.",
            ),
            Self::InUse => f.write_str("O Kluser KVM já está aberto neste computador."),
            Self::Io(error) => write!(f, "Não foi possível usar a pasta de dados: {error}."),
        }
    }
}

impl std::error::Error for FolderError {}

impl From<io::Error> for FolderError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl Folder {
    /// Abre a pasta escolhida, ou a padrão, e a reserva para este programa.
    pub fn open(chosen: Option<PathBuf>) -> Result<Self, FolderError> {
        let service = chosen
            .as_deref()
            .map_or(OsVault::SERVICE.into(), service_for);
        let path = chosen.or_else(usual).ok_or(FolderError::Nowhere)?;
        let mut builder = DirBuilder::new();
        builder.recursive(true);
        // Só quem usa o computador lê a lista de pares.
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&path)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path.join("em-uso"))?;
        match lock.try_lock() {
            Ok(()) => Ok(Self {
                path,
                service,
                _lock: lock,
            }),
            Err(TryLockError::WouldBlock) => Err(FolderError::InUse),
            Err(TryLockError::Error(error)) => Err(error.into()),
        }
    }

    /// Preferências.
    pub fn settings(&self) -> PathBuf {
        self.path.join("ajustes.json")
    }

    /// Computadores pareados.
    pub fn peers(&self) -> PathBuf {
        self.path.join("computadores.json")
    }

    /// Nome da identidade no cofre do sistema.
    pub fn service(&self) -> &str {
        &self.service
    }
}

/// Cada pasta escolhida tem identidade própria: dois programas no mesmo computador são dois pares.
fn service_for(path: &Path) -> String {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let hash = sha256(path.as_os_str().as_encoded_bytes());
    let tag: String = hash.iter().take(6).map(|b| format!("{b:02x}")).collect();
    format!("{} {tag}", OsVault::SERVICE)
}

/// Pasta padrão de cada sistema, só deste computador.
fn usual() -> Option<PathBuf> {
    let variable = |name| {
        let value = PathBuf::from(std::env::var_os(name)?);
        value.is_absolute().then_some(value)
    };
    if cfg!(windows) {
        return Some(variable("LOCALAPPDATA")?.join("Kluser KVM"));
    }
    let home = std::env::home_dir().filter(|h| h.is_absolute());
    if cfg!(target_os = "macos") {
        return Some(home?.join("Library/Application Support/Kluser KVM"));
    }
    let config = variable("XDG_CONFIG_HOME").or_else(|| Some(home?.join(".config")));
    Some(config?.join("kluser-kvm"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uma_pasta_serve_a_um_programa_por_vez() {
        let base = tempfile::tempdir().expect("pasta temporária");
        let path = base.path().join("nova").join("pasta");
        let first = Folder::open(Some(path.clone())).expect("pasta");
        let second = Folder::open(Some(path.clone()));
        assert!(matches!(second, Err(FolderError::InUse)));
        drop(first);
        Folder::open(Some(path)).expect("livre de novo");
    }

    #[test]
    fn cada_pasta_escolhida_tem_a_propria_identidade() {
        let a = service_for(Path::new("a"));
        assert_eq!(a, service_for(Path::new("a")));
        assert_ne!(a, service_for(Path::new("b")));
        assert_ne!(a, OsVault::SERVICE);
        assert!(usual().is_some_and(|p| p.is_absolute()));
    }
}
