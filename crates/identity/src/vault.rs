use std::sync::Mutex;

use zeroize::Zeroizing;

/// Por que o cofre não serviu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VaultError {
    /// Não há cofre nesta sessão.
    Unavailable,
    /// O cofre existe e está bloqueado, ou a pessoa negou o acesso.
    Locked,
    /// O que está guardado não é uma identidade.
    Corrupted,
    /// O cofre aceitou a gravação e não a devolveu.
    NotPersisted,
    /// Falha do sistema.
    Failed,
}

impl std::fmt::Display for VaultError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unavailable => {
                "Não há cofre de senhas nesta sessão. No Linux, inicie o GNOME Keyring ou o KWallet, \
                 ou use uma identidade temporária, que exige parear de novo a cada vez."
            }
            Self::Locked => "O cofre de senhas está bloqueado. Desbloqueie-o e tente de novo.",
            Self::Corrupted => {
                "A identidade guardada está danificada. Crie uma nova e pareie de novo."
            }
            Self::NotPersisted => "O cofre de senhas não guardou a identidade.",
            Self::Failed => "O cofre de senhas do sistema falhou.",
        })
    }
}

impl std::error::Error for VaultError {}

/// Lugar que guarda a semente de 32 bytes da chave privada.
pub trait Vault {
    /// Lê, ou `None` se nunca foi gravada.
    fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, VaultError>;
    /// Grava, substituindo.
    fn store(&self, seed: &[u8; 32]) -> Result<(), VaultError>;
    /// Apaga. Não existir não é erro.
    fn delete(&self) -> Result<(), VaultError>;
}

/// Cofre em memória, para testes e simulações.
#[derive(Default)]
pub struct MemoryVault(Mutex<Option<Zeroizing<Vec<u8>>>>);

impl MemoryVault {
    /// Cofre com um conteúdo qualquer, inclusive inválido.
    pub fn with(content: &[u8]) -> Self {
        Self(Mutex::new(Some(Zeroizing::new(content.to_vec()))))
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Zeroizing<Vec<u8>>>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Vault for MemoryVault {
    fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, VaultError> {
        Ok(self.slot().clone())
    }

    fn store(&self, seed: &[u8; 32]) -> Result<(), VaultError> {
        *self.slot() = Some(Zeroizing::new(seed.to_vec()));
        Ok(())
    }

    fn delete(&self) -> Result<(), VaultError> {
        *self.slot() = None;
        Ok(())
    }
}

/// Cofre do sistema: Keychain, Gerenciador de Credenciais do Windows ou Secret Service.
#[cfg(feature = "os-vault")]
pub struct OsVault(keyring_core::Entry);

#[cfg(feature = "os-vault")]
impl OsVault {
    /// Serviço usado pelo programa instalado.
    pub const SERVICE: &'static str = "Kluser KVM";

    /// Abre a entrada de `service`. Não lê nem grava nada ainda.
    pub fn open(service: &str) -> Result<Self, VaultError> {
        keyring::Entry::store_status()
            .as_ref()
            .map_err(|_| VaultError::Unavailable)?;
        // No Windows o padrão acompanha a conta em outros computadores do domínio. A identidade é
        // desta instalação, então fica aqui.
        let options = if cfg!(windows) {
            std::collections::HashMap::from([("persistence", "Local")])
        } else {
            std::collections::HashMap::new()
        };
        keyring_core::Entry::new_with_modifiers(service, "identidade-v1", &options)
            .map(Self)
            .map_err(translate)
    }
}

#[cfg(feature = "os-vault")]
fn translate(error: keyring_core::Error) -> VaultError {
    use keyring_core::Error;
    match error {
        Error::NoStorageAccess(_) => VaultError::Locked,
        Error::NoDefaultStore | Error::NotSupportedByStore(_) => VaultError::Unavailable,
        Error::BadEncoding(_) | Error::BadDataFormat(..) | Error::Ambiguous(_) => {
            VaultError::Corrupted
        }
        _ => VaultError::Failed,
    }
}

#[cfg(feature = "os-vault")]
impl Vault for OsVault {
    fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, VaultError> {
        match self.0.get_secret() {
            Ok(secret) => Ok(Some(Zeroizing::new(secret))),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(error) => Err(translate(error)),
        }
    }

    fn store(&self, seed: &[u8; 32]) -> Result<(), VaultError> {
        self.0.set_secret(seed).map_err(translate)
    }

    fn delete(&self) -> Result<(), VaultError> {
        match self.0.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(error) => Err(translate(error)),
        }
    }
}
