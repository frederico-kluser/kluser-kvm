//! Uma identidade por instalação. A pasta já está reservada por esta janela.

use std::io::{ErrorKind, Read, Write};

use kkvm_identity::{Identity, Vault, VaultError};
use zeroize::Zeroizing;

use super::{Folder, FolderError, check_file, options};

const KEY: &str = "identidade.key";

impl Folder {
    pub fn identity(&self) -> Result<Identity, FolderError> {
        Identity::load_or_create(self).map_err(|_| FolderError::Identity)
    }
}

impl Vault for Folder {
    fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, VaultError> {
        let mut file = match options().read(true).open(self.path.join(KEY)) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                // Uma chave perdida não autoriza substituir a identidade dos pares salvos.
                if self.peers().try_exists().map_err(|_| VaultError::Failed)? {
                    return Err(VaultError::Corrupted);
                }
                return Ok(None);
            }
            Err(_) => return Err(VaultError::Failed),
        };
        check_file(&file).map_err(|_| VaultError::Locked)?;
        let size = file.metadata().map_err(|_| VaultError::Failed)?.len();
        if !(64..=16_384).contains(&size) {
            return Err(VaultError::Corrupted);
        }
        let mut bytes = Zeroizing::new(vec![0; size as usize]);
        file.read_exact(&mut bytes)
            .map_err(|_| VaultError::Failed)?;
        #[cfg(windows)]
        let mut bytes = dpapi(&mut bytes, false)?;
        // A chave pública no final detecta uma gravação incompleta ou alterada,
        // mesmo quando o tamanho da semente ainda parece válido.
        let (seed, id) = bytes
            .split_first_chunk::<32>()
            .ok_or(VaultError::Corrupted)?;
        if Identity::from_seed(seed).id().as_slice() != id {
            return Err(VaultError::Corrupted);
        }
        bytes.truncate(32);
        Ok(Some(bytes))
    }

    fn store(&self, seed: &[u8; 32]) -> Result<(), VaultError> {
        let mut bytes = Zeroizing::new(vec![0; 64]);
        bytes[..32].copy_from_slice(seed);
        bytes[32..].copy_from_slice(&Identity::from_seed(seed).id());
        #[cfg(windows)]
        let bytes = dpapi(&mut bytes, true)?;
        let mut file = options()
            .write(true)
            .create_new(true)
            .open(self.path.join(KEY))
            .map_err(|_| VaultError::Failed)?;
        check_file(&file).map_err(|_| VaultError::Locked)?;
        file.write_all(&bytes)
            .and_then(|()| file.sync_all())
            .map_err(|_| VaultError::NotPersisted)
    }

    fn delete(&self) -> Result<(), VaultError> {
        // A janela não permite a rotação acidental desta identidade.
        Err(VaultError::Locked)
    }
}

/// DPAPI no escopo da conta, sem a opção de acesso por toda a máquina.
#[cfg(windows)]
fn dpapi(bytes: &mut [u8], protect: bool) -> Result<Zeroizing<Vec<u8>>, VaultError> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };
    use zeroize::Zeroize;

    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into().map_err(|_| VaultError::Corrupted)?,
        pbData: bytes.as_mut_ptr(),
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    let flags = CRYPTPROTECT_UI_FORBIDDEN;
    // SAFETY: a entrada cobre a fatia viva e a saída é gravável. Os demais
    // argumentos são opcionais ou reservados e não há diálogo nem callback.
    let ok = unsafe {
        if protect {
            CryptProtectData(&input, null(), null(), null(), null(), flags, &mut output)
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                flags,
                &mut output,
            )
        }
    };
    if ok == 0 || output.pbData.is_null() {
        return Err(VaultError::Failed);
    }
    // SAFETY: a DPAPI entregou um bloco exclusivo com cbData bytes. A cópia
    // sobrevive ao bloco temporário, que é limpo e liberado exatamente uma vez.
    unsafe {
        let data = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let saved = Zeroizing::new(data.to_vec());
        data.zeroize();
        LocalFree(output.pbData.cast());
        Ok(saved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kkvm_engine::Settings;
    use kkvm_pairing::{LanGrant, Peer, TrustStore};
    use std::fs;

    #[test]
    fn conserva_o_pareamento_local_e_deixa_os_dados_antigos_intactos() {
        let root = tempfile::tempdir().unwrap();
        let base = root.path().join("dados");
        drop(Folder::open(Some(base.clone())).unwrap());
        let old = base.join("computadores.json");
        fs::write(&old, "registro antigo").unwrap();
        let previous = base.join("ajustes.json");
        fs::write(&previous, "ajustes antigos").unwrap();
        let open = || Folder::open(Some(base.clone())).unwrap();
        let folder = open();
        let id = folder.identity().unwrap().id();
        let remote = Identity::ephemeral().id();
        let grant = Some(LanGrant {
            input: true,
            monitor: None,
        });
        let mut list = TrustStore::open(&folder.peers(), id).unwrap();
        assert!(list.iter().next().is_none());
        list.add(Peer {
            id: remote,
            nickname: "Mesa".into(),
            hint: None,
            paired_at: 1,
        })
        .unwrap();
        list.set_lan_grant(&remote, grant).unwrap();
        let mut settings = Settings::load(folder.settings());
        settings.set_nickname("Sala");
        settings.save().unwrap();
        drop(folder);

        let folder = open();
        let again = folder.identity().unwrap().id();
        assert!(id == again);
        let saved = TrustStore::open(&folder.peers(), again).unwrap();
        assert_eq!(saved.lan_grant(&remote), grant);
        assert_eq!(Settings::load(folder.settings()).nickname, "Sala");
        assert_eq!(fs::read_to_string(old).unwrap(), "registro antigo");
        assert_eq!(fs::read_to_string(previous).unwrap(), "ajustes antigos");
    }

    #[test]
    fn identidade_existente_danificada_ou_perdida_nao_e_substituida() {
        let root = tempfile::tempdir().unwrap();
        let folder = Folder::open(Some(root.path().join("dados"))).unwrap();
        let path = folder.path.join(KEY);
        let first = folder.identity().unwrap().id();
        assert!(folder.store(&[5; 32]).is_err());
        assert!(first == folder.identity().unwrap().id());
        fs::write(&path, [0; 64]).unwrap();
        assert!(folder.identity().is_err());
        assert_eq!(fs::metadata(&path).unwrap().len(), 64);
        fs::write(&path, [0; 5]).unwrap();
        assert!(folder.identity().is_err());
        fs::remove_file(&path).unwrap();
        fs::write(folder.peers(), "pares").unwrap();
        assert!(folder.identity().is_err());
        assert!(!path.exists());
    }

    #[test]
    #[cfg(unix)]
    fn arquivos_privados_sem_links_e_sem_permissoes_compartilhadas() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let root = tempfile::tempdir().unwrap();
        let base = root.path().join("dados");
        let folder = Folder::open(Some(base.clone())).unwrap();
        folder.identity().unwrap();
        let path = folder.path.join(KEY);
        let mode = |p: &std::path::Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&folder.path), 0o700);
        assert_eq!(mode(&path), 0o600);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        assert!(folder.identity().is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let other = folder.path.join("outra.key");
        fs::hard_link(&path, &other).unwrap();
        assert!(folder.identity().is_err());
        fs::remove_file(&path).unwrap();
        symlink(&other, &path).unwrap();
        assert!(folder.identity().is_err());
        symlink(other, folder.peers().with_extension("parcial")).unwrap();
        drop(folder);
        assert!(matches!(Folder::open(Some(base)), Err(FolderError::Unsafe)));
    }
}
