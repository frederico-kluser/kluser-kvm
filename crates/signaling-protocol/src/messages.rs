use kkvm_identity::envelope::Signed;
use kkvm_identity::{Hash, PeerId};
use kkvm_session::Grants;
use minicbor::{Decode, Encode};

use crate::NegotiationError;

/// Maior descrição de conexão aceita.
pub const MAX_SDP: usize = 12 * 1024;

/// Identificador aleatório de uma sessão.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Encode, Decode)]
#[cbor(transparent)]
pub struct SessionId(#[cbor(n(0), with = "minicbor::bytes")] pub [u8; 16]);

impl std::fmt::Debug for SessionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SessionId({:02x}{:02x}…)", self.0[0], self.0[1])
    }
}

/// Caminho que a sessão pode usar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Encode, Decode)]
#[cbor(index_only)]
pub enum Route {
    /// Somente a rede local escolhida. Nunca usa a internet.
    #[n(1)]
    LanOnly,
    /// Pela internet: direto quando possível, por relay quando preciso.
    #[n(2)]
    Online,
    /// Pela internet, só por relay. O endereço de cada um não é revelado ao outro.
    #[n(3)]
    RelayOnly,
}

/// Motivo de uma recusa.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Encode, Decode)]
#[cbor(index_only)]
pub enum RefusalReason {
    /// A pessoa recusou.
    #[n(1)]
    Declined,
    /// Já há uma sessão neste computador.
    #[n(2)]
    Busy,
    /// Este computador não consegue receber agora.
    #[n(3)]
    Unable,
    /// Ninguém respondeu a tempo.
    #[n(4)]
    TimedOut,
}

/// Descrição de conexão. Contém endereços e chaves, então nunca aparece em registros.
#[derive(Clone, PartialEq, Eq, Encode, Decode)]
#[cbor(transparent)]
pub struct Sdp(#[n(0)] pub String);

impl std::fmt::Debug for Sdp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Sdp({} bytes)", self.0.len())
    }
}

impl Sdp {
    pub(crate) fn check(&self) -> Result<(), NegotiationError> {
        if self.0.is_empty() || self.0.len() > MAX_SDP {
            return Err(NegotiationError::Description);
        }
        Ok(())
    }
}

/// Permissões no formato da mensagem: bit 0 entrada, bit 1 imagem. Outro bit é erro, para que uma
/// permissão desconhecida nunca seja ignorada em silêncio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Permissions(u8);

impl From<Grants> for Permissions {
    fn from(grants: Grants) -> Self {
        Self(u8::from(grants.input) | u8::from(grants.video) << 1)
    }
}

impl From<Permissions> for Grants {
    fn from(permissions: Permissions) -> Self {
        Self {
            input: permissions.0 & 1 != 0,
            video: permissions.0 & 2 != 0,
        }
    }
}

impl<C> Encode<C> for Permissions {
    fn encode<W: minicbor::encode::Write>(
        &self,
        e: &mut minicbor::Encoder<W>,
        _: &mut C,
    ) -> Result<(), minicbor::encode::Error<W::Error>> {
        e.u8(self.0)?.ok()
    }
}

impl<'b, C> Decode<'b, C> for Permissions {
    fn decode(d: &mut minicbor::Decoder<'b>, _: &mut C) -> Result<Self, minicbor::decode::Error> {
        let bits = d.u8()?;
        if bits > 0b11 {
            return Err(minicbor::decode::Error::message("permissão desconhecida"));
        }
        Ok(Self(bits))
    }
}

#[derive(Debug, Encode, Decode)]
#[cbor(map)]
pub(crate) struct Invite {
    #[n(1)]
    pub protocol: u8,
    #[n(2)]
    pub session: SessionId,
    #[cbor(n(3), with = "minicbor::bytes")]
    pub to: PeerId,
    #[cbor(n(4), with = "minicbor::bytes")]
    pub nonce: [u8; 32],
    #[n(5)]
    pub wants: Permissions,
    #[n(6)]
    pub route: Route,
    #[n(7)]
    pub issued_at: u64,
}

#[derive(Debug, Encode, Decode)]
#[cbor(map)]
pub(crate) struct Grant {
    #[n(1)]
    pub session: SessionId,
    #[cbor(n(2), with = "minicbor::bytes")]
    pub to: PeerId,
    #[cbor(n(3), with = "minicbor::bytes")]
    pub previous: Hash,
    #[cbor(n(4), with = "minicbor::bytes")]
    pub nonce: [u8; 32],
    #[n(5)]
    pub granted: Permissions,
}

#[derive(Debug, Encode, Decode)]
#[cbor(map)]
pub(crate) struct Refusal {
    #[n(1)]
    pub session: SessionId,
    #[cbor(n(2), with = "minicbor::bytes")]
    pub to: PeerId,
    #[cbor(n(3), with = "minicbor::bytes")]
    pub previous: Hash,
    #[n(4)]
    pub reason: RefusalReason,
}

#[derive(Debug, Encode, Decode)]
#[cbor(map)]
pub(crate) struct Offer {
    #[n(1)]
    pub session: SessionId,
    #[cbor(n(2), with = "minicbor::bytes")]
    pub to: PeerId,
    #[cbor(n(3), with = "minicbor::bytes")]
    pub previous: Hash,
    #[n(4)]
    pub generation: u32,
    #[n(5)]
    pub granted: Permissions,
    #[n(6)]
    pub sdp: Sdp,
}

#[derive(Debug, Encode, Decode)]
#[cbor(map)]
pub(crate) struct Answer {
    #[n(1)]
    pub session: SessionId,
    #[cbor(n(2), with = "minicbor::bytes")]
    pub to: PeerId,
    #[cbor(n(3), with = "minicbor::bytes")]
    pub previous: Hash,
    #[n(4)]
    pub generation: u32,
    #[n(5)]
    pub granted: Permissions,
    #[n(6)]
    pub sdp: Sdp,
}

#[derive(Debug, Encode, Decode)]
#[cbor(map)]
pub(crate) struct Cancel {
    #[n(1)]
    pub session: SessionId,
    #[cbor(n(2), with = "minicbor::bytes")]
    pub to: PeerId,
}

// O papel de cada um faz parte do domínio: só quem controla assina convites e propostas, e só quem
// recebe assina autorizações e respostas.
impl Signed for Invite {
    const DOMAIN: &'static str = "kluser-kvm/convite/v1/quem-controla";
}
impl Signed for Grant {
    const DOMAIN: &'static str = "kluser-kvm/autorizacao/v1/quem-recebe";
}
impl Signed for Refusal {
    const DOMAIN: &'static str = "kluser-kvm/recusa/v1/quem-recebe";
}
impl Signed for Offer {
    const DOMAIN: &'static str = "kluser-kvm/proposta/v1/quem-controla";
}
impl Signed for Answer {
    const DOMAIN: &'static str = "kluser-kvm/resposta/v1/quem-recebe";
}
impl Signed for Cancel {
    const DOMAIN: &'static str = "kluser-kvm/desistencia/v1";
}
