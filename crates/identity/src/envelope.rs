//! Perfil único de assinatura: COSE_Sign1 com Ed25519 e uma só forma válida.
//!
//! - cabeçalho protegido com algoritmo Ed25519 (-19) e a chave pública de quem assina;
//! - cabeçalho não protegido vazio, conteúdo presente, sem extensões críticas;
//! - o domínio de uso entra como dado externo, então uma assinatura feita para um fim nunca vale
//!   para outro;
//! - bytes que não sejam exatamente os que este código produziria são recusados.

use coset::iana::Algorithm;
use coset::{
    CborSerializable, CoseSign1, CoseSign1Builder, HeaderBuilder, RegisteredLabelWithPrivate,
};
use minicbor::{Decode, Encode};

use crate::{Identity, PeerId, verify};

/// Tamanho máximo de um envelope.
pub const MAX_ENVELOPE: usize = 16 * 1024;

/// Por que um envelope foi recusado. Não diz qual byte falhou nem repete o conteúdo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnvelopeError {
    /// Maior do que [`MAX_ENVELOPE`].
    TooLarge,
    /// Não segue o perfil.
    Malformed,
    /// Assinado por outra instalação.
    WrongSigner,
    /// Assinatura inválida, ou feita para outro fim.
    BadSignature,
    /// O conteúdo não corresponde ao tipo esperado.
    BadContent,
}

impl std::fmt::Display for EnvelopeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::TooLarge => "mensagem grande demais",
            Self::Malformed => "mensagem fora do formato",
            Self::WrongSigner => "mensagem assinada por outro computador",
            Self::BadSignature => "assinatura inválida",
            Self::BadContent => "conteúdo inesperado",
        })
    }
}

impl std::error::Error for EnvelopeError {}

/// Mensagem que viaja assinada. Cada tipo tem um domínio próprio.
pub trait Signed: Encode<()> + for<'b> Decode<'b, ()> {
    /// Fim a que a assinatura se destina.
    const DOMAIN: &'static str;
}

/// Assina uma mensagem.
pub fn seal<M: Signed>(identity: &Identity, message: &M) -> Vec<u8> {
    let payload = minicbor::to_vec(message).expect("escrever em memória não falha");
    build(identity.id(), payload)
        .create_signature(M::DOMAIN.as_bytes(), |tbs| identity.sign(tbs).to_vec())
        .build()
        .to_vec()
        .expect("envelope próprio é sempre válido")
}

fn build(signer: PeerId, payload: Vec<u8>) -> CoseSign1Builder {
    let header = HeaderBuilder::new()
        .algorithm(Algorithm::Ed25519)
        .key_id(signer.to_vec())
        .build();
    CoseSign1Builder::new().protected(header).payload(payload)
}

/// Abre uma mensagem que precisa ter sido assinada por `sender`.
pub fn open<M: Signed>(bytes: &[u8], sender: &PeerId) -> Result<M, EnvelopeError> {
    let (signer, sign1) = parse(bytes)?;
    if signer != *sender {
        return Err(EnvelopeError::WrongSigner);
    }
    check(&signer, sign1)
}

/// Abre uma mensagem de alguém ainda desconhecido e diz quem a assinou. Prova só a posse da chave;
/// a confiança depende de as duas pessoas compararem o número de segurança.
pub fn open_from_anyone<M: Signed>(bytes: &[u8]) -> Result<(PeerId, M), EnvelopeError> {
    let (signer, sign1) = parse(bytes)?;
    if !crate::is_valid(&signer) {
        return Err(EnvelopeError::BadSignature);
    }
    Ok((signer, check(&signer, sign1)?))
}

/// Quem diz ter assinado, sem conferir a assinatura. Serve só para achar a chave esperada.
pub fn claimed_signer(bytes: &[u8]) -> Option<PeerId> {
    parse(bytes).ok().map(|(signer, _)| signer)
}

fn parse(bytes: &[u8]) -> Result<(PeerId, CoseSign1), EnvelopeError> {
    if bytes.len() > MAX_ENVELOPE {
        return Err(EnvelopeError::TooLarge);
    }
    let sign1 = CoseSign1::from_slice(bytes).map_err(|_| EnvelopeError::Malformed)?;
    let header = &sign1.protected.header;
    let signer: PeerId = header
        .key_id
        .as_slice()
        .try_into()
        .map_err(|_| EnvelopeError::Malformed)?;
    let expected = RegisteredLabelWithPrivate::Assigned(Algorithm::Ed25519);
    let payload = sign1.payload.clone().ok_or(EnvelopeError::Malformed)?;
    if header.alg.as_ref() != Some(&expected) {
        return Err(EnvelopeError::Malformed);
    }
    // Remonta o envelope pelo único caminho permitido e exige os mesmos bytes. Isso recusa, de uma
    // vez, campos extras, extensões, cabeçalho não protegido e qualquer codificação alternativa.
    let canonical = build(signer, payload)
        .signature(sign1.signature.clone())
        .build()
        .to_vec()
        .map_err(|_| EnvelopeError::Malformed)?;
    if canonical != bytes {
        return Err(EnvelopeError::Malformed);
    }
    Ok((signer, sign1))
}

fn check<M: Signed>(signer: &PeerId, sign1: CoseSign1) -> Result<M, EnvelopeError> {
    sign1.verify_signature(M::DOMAIN.as_bytes(), |signature, tbs| {
        verify(signer, tbs, signature)
            .then_some(())
            .ok_or(EnvelopeError::BadSignature)
    })?;
    let payload = sign1.payload.unwrap_or_default();
    let message: M = minicbor::decode(&payload).map_err(|_| EnvelopeError::BadContent)?;
    // Mesma regra para o conteúdo: chaves em ordem, sem repetição, sobra ou forma alternativa.
    let canonical = minicbor::to_vec(&message).map_err(|_| EnvelopeError::BadContent)?;
    if canonical != payload {
        return Err(EnvelopeError::BadContent);
    }
    Ok(message)
}
