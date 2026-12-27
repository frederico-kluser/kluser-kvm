//! Provedor de relay (TURN), usado quando não há caminho direto entre os dois computadores.
//!
//! Quem decide se uma credencial pode ser pedida é o núcleo, em [`crate::hub`]. Aqui só se fala com o
//! provedor. A chave de serviço nunca sai deste módulo: não aparece em erro, em `Debug` nem na
//! resposta a ninguém.

mod cloudflare;
mod fake;

pub use cloudflare::Cloudflare;
pub use fake::{FakeRelay, Mode};

use std::path::PathBuf;
use std::pin::Pin;
use std::time::Duration;

use zeroize::Zeroizing;

/// Trabalho em andamento, sem prender o provedor.
pub type Pending<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// Credencial temporária, de um só participante.
#[derive(Clone, PartialEq, Eq)]
pub struct Credential {
    /// Endereços `turn:` e `turns:`.
    pub urls: Vec<String>,
    /// Usuário temporário.
    pub username: String,
    /// Senha temporária.
    pub password: String,
}

impl std::fmt::Debug for Credential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Credential({} endereços)", self.urls.len())
    }
}

/// Por que o provedor não atendeu. Não guarda a resposta dele.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayFailure {
    /// A chave de serviço não pôde ser lida, ou o provedor não a aceitou.
    Key,
    /// Sem resposta, resposta de erro ou fora do formato.
    Unavailable,
}

/// Quem emite credenciais de relay.
pub trait RelayProvider: Send + Sync {
    /// Emite uma credencial válida por `lifetime`.
    fn issue(&self, lifetime: Duration) -> Pending<Result<Credential, RelayFailure>>;

    /// Invalida uma credencial antes do prazo.
    fn revoke(&self, username: &str) -> Pending<Result<(), RelayFailure>>;
}

/// Chave de serviço do provedor.
pub enum ServiceKey {
    /// Relida a cada uso: trocar o arquivo troca a chave, sem reiniciar.
    File(PathBuf),
    /// Recebida do ambiente.
    Memory(Zeroizing<String>),
}

impl std::fmt::Debug for ServiceKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ServiceKey")
    }
}

/// Por que a chave de serviço não serve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyError {
    /// O arquivo não pôde ser lido.
    Unreadable,
    /// Outras contas do computador podem ler o arquivo.
    Exposed,
    /// O conteúdo não parece uma chave.
    Malformed,
}

impl std::fmt::Display for KeyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unreadable => "Não foi possível ler o arquivo da chave do relay.",
            Self::Exposed => {
                "Outras contas podem ler o arquivo da chave do relay. Rode `chmod 600` nele."
            }
            Self::Malformed => "O conteúdo não parece uma chave de relay.",
        })
    }
}

impl std::error::Error for KeyError {}

impl ServiceKey {
    /// Lê e confere a chave.
    pub fn read(&self) -> Result<Zeroizing<String>, KeyError> {
        let text = match self {
            Self::Memory(key) => key.clone(),
            Self::File(path) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let mode = std::fs::metadata(path).map(|m| m.permissions().mode());
                    if mode.map_err(|_| KeyError::Unreadable)? & 0o077 != 0 {
                        return Err(KeyError::Exposed);
                    }
                }
                Zeroizing::new(std::fs::read_to_string(path).map_err(|_| KeyError::Unreadable)?)
            }
        };
        let key = text.trim();
        let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.');
        if !(16..=256).contains(&key.len()) || !key.bytes().all(plain) {
            return Err(KeyError::Malformed);
        }
        Ok(Zeroizing::new(key.to_owned()))
    }
}
