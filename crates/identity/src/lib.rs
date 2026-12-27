//! Identidade de uma instalação.
//!
//! Cada instalação tem um par Ed25519. A chave pública, de 32 bytes, é a identidade: não há nome,
//! conta ou certificado que valha por ela. A privada fica no cofre do sistema e nunca aparece em
//! arquivo, registro ou mensagem. A decisão está em `docs/adr/identidade.md`.

#![forbid(unsafe_code)]

pub mod envelope;
mod vault;

#[cfg(feature = "os-vault")]
pub use vault::OsVault;
pub use vault::{MemoryVault, Vault, VaultError};

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

/// Chave pública de uma instalação.
pub type PeerId = [u8; 32];

/// Resumo SHA-256.
pub type Hash = [u8; 32];

/// Um instante nos dois relógios que importam.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Moment {
    /// Monotônico, desde uma origem qualquer deste processo. Decide prazos.
    pub mono: std::time::Duration,
    /// Segundos desde 1970, segundo este computador. Serve só para reconhecer mensagens antigas.
    pub unix: u64,
}

/// Quanto dois relógios de parede podem divergir sem atrapalhar.
pub const CLOCK_SKEW: u64 = 120;

/// Bytes aleatórios do sistema. Sem uma fonte segura não há o que fazer, então a falha é fatal.
pub fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).expect("o sistema não forneceu bytes aleatórios");
    bytes
}

/// SHA-256 de um conteúdo.
pub fn sha256(content: &[u8]) -> Hash {
    Sha256::digest(content).into()
}

/// Par de chaves desta instalação. A parte privada é apagada da memória quando sai de uso.
pub struct Identity {
    key: SigningKey,
    ephemeral: bool,
}

impl std::fmt::Debug for Identity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Identity")
            .field("ephemeral", &self.ephemeral)
            .finish_non_exhaustive()
    }
}

impl Identity {
    /// Recupera a identidade guardada, ou cria uma na primeira vez.
    ///
    /// Falha de cofre é erro: a chave nunca é gravada em outro lugar. Conteúdo danificado também é
    /// erro, porque trocá-lo em silêncio invalidaria os pareamentos sem ninguém saber.
    pub fn load_or_create(vault: &dyn Vault) -> Result<Self, VaultError> {
        if let Some(seed) = vault.load()? {
            return Self::from_secret(&seed);
        }
        Self::create(vault)
    }

    /// Troca a identidade. Quem confiava na anterior deixa de reconhecer esta instalação.
    pub fn rotate(vault: &dyn Vault) -> Result<Self, VaultError> {
        vault.delete()?;
        Self::create(vault)
    }

    /// Identidade que existe só enquanto o programa roda. Exige parear de novo a cada vez.
    pub fn ephemeral() -> Self {
        Self {
            key: SigningKey::from_bytes(&Zeroizing::new(random())),
            ephemeral: true,
        }
    }

    /// Identidade fixa, para vetores de teste.
    pub fn from_seed(seed: &[u8; 32]) -> Self {
        Self {
            key: SigningKey::from_bytes(seed),
            ephemeral: true,
        }
    }

    fn create(vault: &dyn Vault) -> Result<Self, VaultError> {
        vault.store(&Zeroizing::new(random()))?;
        // Relê o que ficou guardado: confirma a gravação e, se outro processo criou a identidade ao
        // mesmo tempo, os dois seguem com a mesma.
        let seed = vault.load()?.ok_or(VaultError::NotPersisted)?;
        Self::from_secret(&seed)
    }

    fn from_secret(secret: &[u8]) -> Result<Self, VaultError> {
        let seed: Zeroizing<[u8; 32]> =
            Zeroizing::new(secret.try_into().map_err(|_| VaultError::Corrupted)?);
        Ok(Self {
            key: SigningKey::from_bytes(&seed),
            ephemeral: false,
        })
    }

    /// Chave pública.
    pub fn id(&self) -> PeerId {
        self.key.verifying_key().to_bytes()
    }

    /// Se a identidade se perde ao fechar o programa.
    pub fn is_ephemeral(&self) -> bool {
        self.ephemeral
    }

    /// Assina. Prefira [`envelope::seal`], que separa os domínios de uso.
    fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.key.sign(message).to_bytes()
    }

    /// Chave privada em PKCS #8, só para a biblioteca de TLS provar a posse dela.
    pub fn tls_private_key(&self) -> Zeroizing<Vec<u8>> {
        // Prefixo fixo de `PrivateKeyInfo` com o algoritmo Ed25519 (RFC 8410).
        const PREFIX: [u8; 16] = [
            0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22,
            0x04, 0x20,
        ];
        let mut der = Zeroizing::new(Vec::with_capacity(PREFIX.len() + 32));
        der.extend_from_slice(&PREFIX);
        der.extend_from_slice(&*Zeroizing::new(self.key.to_bytes()));
        der
    }
}

/// Chave pública no formato `SubjectPublicKeyInfo` (RFC 8410), usado pelo TLS com chave crua.
pub fn public_key_info(id: &PeerId) -> [u8; 44] {
    const PREFIX: [u8; 12] = [
        0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
    ];
    let mut info = [0; 44];
    info[..12].copy_from_slice(&PREFIX);
    info[12..].copy_from_slice(id);
    info
}

/// Chave pública contida em um `SubjectPublicKeyInfo` Ed25519. Qualquer outra forma é recusada.
pub fn peer_from_key_info(info: &[u8]) -> Option<PeerId> {
    let id: PeerId = info.get(12..)?.try_into().ok()?;
    (public_key_info(&id) == info && is_valid(&id)).then_some(id)
}

/// Se os 32 bytes são uma chave pública utilizável. Recusa pontos fracos, com os quais uma mesma
/// assinatura serviria para mensagens diferentes.
pub fn is_valid(id: &PeerId) -> bool {
    VerifyingKey::from_bytes(id).is_ok_and(|key| !key.is_weak())
}

fn verify(id: &PeerId, message: &[u8], signature: &[u8]) -> bool {
    let (Ok(key), Ok(signature)) = (
        VerifyingKey::from_bytes(id),
        Signature::from_slice(signature),
    ) else {
        return false;
    };
    key.verify_strict(message, &signature).is_ok()
}
