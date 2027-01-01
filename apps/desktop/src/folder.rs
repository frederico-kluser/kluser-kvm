//! Pasta de dados: preferências, computadores pareados e a trava que impede dois programas ao mesmo tempo.

mod identity;

use std::fmt;
use std::fs::{DirBuilder, File, Metadata, OpenOptions, TryLockError};
use std::io;
use std::path::PathBuf;

const REDUCED_MOTION: &str = "reduzir-movimento";

/// Pasta de dados em uso por este programa. A trava some com ele, mesmo que ele caia.
pub struct Folder {
    path: PathBuf,
    _lock: File,
}

/// Por que a pasta não pôde ser usada.
#[derive(Debug)]
pub enum FolderError {
    /// O sistema não diz onde guardar.
    Nowhere,
    /// Outro programa aberto usa a mesma pasta.
    InUse,
    /// Um link ou permissões inadequadas exporiam os dados da instalação.
    Unsafe,
    /// A identidade local não pôde ser carregada ou criada.
    Identity,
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
            Self::Unsafe => f.write_str(
                "Escolha uma pasta privada desta conta, sem links nos arquivos da instalação.",
            ),
            Self::Identity => f.write_str(
                "Não foi possível abrir a identidade local. Confira as permissões da pasta ou restaure a cópia de segurança da instalação.",
            ),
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
        let base = chosen.or_else(usual).ok_or(FolderError::Nowhere)?;
        // Os pares e ajustes vinculados à identidade do cofre antigo permanecem
        // intactos na raiz. A nova identidade exige novo pareamento.
        let path = base.join("instalacao");
        let mut builder = DirBuilder::new();
        builder.recursive(true);
        // Só quem usa o computador lê a lista de pares.
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&base)?;
        let root = base.symlink_metadata()?;
        if !root.is_dir() || !owned(&root) {
            return Err(FolderError::Unsafe);
        }
        builder.create(&path)?;
        let directory = path.symlink_metadata()?;
        if !directory.is_dir() || !private(&directory) {
            return Err(FolderError::Unsafe);
        }
        let lock = options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path.join("em-uso"))?;
        check_file(&lock)?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(FolderError::InUse),
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
        let folder = Self { path, _lock: lock };
        // A troca atômica dos JSON usa arquivos .parcial na mesma pasta privada.
        // Recuse também links nesses caminhos antes de entregar os nomes ao motor.
        for file in [folder.settings(), folder.peers()] {
            for path in [file.with_extension("parcial"), file] {
                match path.symlink_metadata() {
                    Ok(info) if info.is_file() && private(&info) => {}
                    Ok(_) => return Err(FolderError::Unsafe),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e.into()),
                }
            }
        }
        Ok(folder)
    }

    /// Preferências.
    pub fn settings(&self) -> PathBuf {
        self.path.join("ajustes.json")
    }

    /// Computadores pareados.
    pub fn peers(&self) -> PathBuf {
        self.path.join("computadores.json")
    }

    /// Apenas um marcador privado e vazio representa esta preferência.
    pub fn reduced_motion(&self) -> Result<bool, FolderError> {
        match self.path.join(REDUCED_MOTION).symlink_metadata() {
            Ok(info) if info.is_file() && info.len() == 0 && private(&info) => Ok(true),
            Ok(_) => Err(FolderError::Unsafe),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// Não sobrescreve nem remove um arquivo estranho no lugar do marcador.
    pub fn set_reduced_motion(&self, reduced: bool) -> Result<(), FolderError> {
        if self.reduced_motion()? == reduced {
            return Ok(());
        }
        let path = self.path.join(REDUCED_MOTION);
        if reduced {
            let marker = options().write(true).create_new(true).open(path)?;
            check_file(&marker)?;
        } else {
            std::fs::remove_file(path)?;
        }
        Ok(())
    }

    /// Reserva a apresentação inicial dos diálogos uma única vez por instalação.
    /// O arquivo vazio não registra respostas nem autoriza acesso a nenhum par.
    #[cfg(any(target_os = "macos", test))]
    pub fn begin_permissions(&self) -> bool {
        options()
            .write(true)
            .create_new(true)
            .open(self.path.join("permissoes-macos"))
            .is_ok()
    }
}

fn options() -> OpenOptions {
    let mut options = File::options();
    #[cfg(unix)]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        // Também evita esperar ao abrir um FIFO no lugar de um arquivo.
        let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK;
        options.mode(0o600).custom_flags(flags.bits().cast_signed());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    options
}

fn owned(info: &Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        info.uid() == rustix::process::geteuid().as_raw() && info.mode() & 0o022 == 0
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
    }
}

fn private(info: &Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let mode = if info.is_dir() { 0o700 } else { 0o600 };
        if info.mode() & 0o777 != mode || (info.is_file() && info.nlink() != 1) {
            return false;
        }
    }
    owned(info)
}

fn check_file(file: &File) -> Result<(), FolderError> {
    let info = file.metadata()?;
    if !info.is_file() || !private(&info) {
        return Err(FolderError::Unsafe);
    }
    Ok(())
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
        // O macOS pode manter a pasta padrão em outro volume. Valide o
        // proprietário e o modo do destino e mantenha a subpasta privada.
        let path = home?.join("Library/Application Support/Kluser KVM");
        return Some(path.canonicalize().unwrap_or(path));
    }
    let config = variable("XDG_CONFIG_HOME").or_else(|| Some(home?.join(".config")));
    Some(config?.join("kluser-kvm"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reduzir_movimento_permanece_ao_reabrir_a_mesma_instalacao() {
        let root = tempfile::tempdir().unwrap();
        let open = |name: &str| Folder::open(Some(root.path().join(name))).unwrap();
        let folder = open("a");
        assert!(!folder.reduced_motion().unwrap());
        folder.set_reduced_motion(true).unwrap();
        let marker = folder.path.join(REDUCED_MOTION);
        assert!(std::fs::read(&marker).unwrap().is_empty());
        drop(folder);

        assert!(!open("b").reduced_motion().unwrap());
        let again = open("a");
        assert!(again.reduced_motion().unwrap());
        again.set_reduced_motion(false).unwrap();
        drop(again);
        assert!(!marker.exists());
        assert!(!open("a").reduced_motion().unwrap());
    }

    #[test]
    fn reduzir_movimento_nao_modifica_arquivos_estranhos() {
        let root = tempfile::tempdir().unwrap();
        let folder = Folder::open(Some(root.path().to_owned())).unwrap();
        let path = folder.path.join(REDUCED_MOTION);
        std::fs::write(&path, b"dados").unwrap();
        for reduced in [false, true] {
            assert!(matches!(
                folder.set_reduced_motion(reduced),
                Err(FolderError::Unsafe)
            ));
        }
        assert_eq!(std::fs::read(path).unwrap(), b"dados");
    }

    #[cfg(unix)]
    #[test]
    fn reduzir_movimento_recusa_um_link_ate_para_um_marcador_valido() {
        let root = tempfile::tempdir().unwrap();
        let folder = Folder::open(Some(root.path().to_owned())).unwrap();
        folder.set_reduced_motion(true).unwrap();
        let marker = folder.path.join(REDUCED_MOTION);
        let other = folder.path.join("outro");
        std::fs::rename(&marker, &other).unwrap();
        std::os::unix::fs::symlink(&other, &marker).unwrap();
        assert!(matches!(folder.reduced_motion(), Err(FolderError::Unsafe)));
        assert!(folder.set_reduced_motion(false).is_err());
        assert!(marker.is_symlink() && other.is_file());
    }

    #[test]
    fn abrir_a_pasta_nao_consume_os_dialogos_da_primeira_janela() {
        let root = tempfile::tempdir().unwrap();
        let open = |name: &str| Folder::open(Some(root.path().join(name))).unwrap();
        drop(open("a"));
        let first = open("a");
        assert!(first.begin_permissions());
        assert!(!first.begin_permissions());
        assert!(
            std::fs::read(first.path.join("permissoes-macos"))
                .unwrap()
                .is_empty()
        );
        drop(first);
        assert!(!open("a").begin_permissions());
        assert!(open("b").begin_permissions());
    }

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
        let root = tempfile::tempdir().unwrap();
        let identity = |name: &str| {
            let folder = Folder::open(Some(root.path().join(name))).unwrap();
            let me = folder.identity().unwrap();
            assert!(!me.is_ephemeral());
            me.id()
        };
        let first = identity("a");
        assert!(first == identity("a"));
        assert!(first != identity("b"));
        assert!(usual().is_some_and(|p| p.is_absolute()));
    }
}
