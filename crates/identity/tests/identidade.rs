//! S01: identidade estável, cofre que falha fechado e envelopes com uma só forma.

use kkvm_identity::envelope::{self, EnvelopeError, Signed};
use kkvm_identity::{
    Identity, MemoryVault, Vault, VaultError, peer_from_key_info, public_key_info,
};
use minicbor::{Decode, Encode};
use zeroize::Zeroizing;

#[derive(Debug, PartialEq, Encode, Decode)]
#[cbor(map)]
struct Note {
    #[n(1)]
    number: u32,
    #[n(2)]
    text: String,
}

impl Signed for Note {
    const DOMAIN: &'static str = "teste/nota";
}

#[derive(Debug, PartialEq, Encode, Decode)]
#[cbor(map)]
struct SameShape {
    #[n(1)]
    number: u32,
    #[n(2)]
    text: String,
}

impl Signed for SameShape {
    const DOMAIN: &'static str = "teste/outro-fim";
}

fn note() -> Note {
    Note {
        number: 7,
        text: "olá".into(),
    }
}

#[test]
fn reinicio_conserva_e_rotacao_troca() {
    let vault = MemoryVault::default();
    let first = Identity::load_or_create(&vault).expect("cria");
    assert_eq!(
        Identity::load_or_create(&vault).expect("relê").id(),
        first.id()
    );
    assert!(!first.is_ephemeral());

    let rotated = Identity::rotate(&vault).expect("troca");
    assert_ne!(rotated.id(), first.id());
    let old = envelope::seal(&first, &note());
    assert_eq!(
        envelope::open::<Note>(&old, &rotated.id()),
        Err(EnvelopeError::WrongSigner)
    );
}

#[test]
fn cofre_danificado_nao_e_substituido_em_silencio() {
    let vault = MemoryVault::with(b"curto");
    assert_eq!(
        Identity::load_or_create(&vault).err(),
        Some(VaultError::Corrupted)
    );
    assert_eq!(&**vault.load().expect("lê").expect("continua lá"), b"curto");
}

struct Broken;
impl Vault for Broken {
    fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, VaultError> {
        Ok(None)
    }
    fn store(&self, _: &[u8; 32]) -> Result<(), VaultError> {
        Ok(())
    }
    fn delete(&self) -> Result<(), VaultError> {
        Ok(())
    }
}

#[test]
fn cofre_que_nao_guarda_e_erro_e_nao_vira_identidade_temporaria() {
    assert_eq!(
        Identity::load_or_create(&Broken).err(),
        Some(VaultError::NotPersisted)
    );
}

#[test]
fn chave_privada_nao_aparece_em_diagnostico() {
    let identity = Identity::from_seed(&[0x5A; 32]);
    let shown = format!("{identity:?}");
    assert!(!shown.to_lowercase().contains("5a5a"), "{shown}");
    assert!(!shown.contains("90, 90"), "{shown}");
}

/// Chave pública e assinatura do primeiro vetor da RFC 8032, seção 7.1.
#[test]
fn chave_publica_segue_a_rfc_8032() {
    let seed = hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60");
    let identity = Identity::from_seed(&seed.try_into().expect("32 bytes"));
    let expected = hex("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a");
    assert_eq!(identity.id().as_slice(), expected);

    let info = public_key_info(&identity.id());
    assert_eq!(peer_from_key_info(&info), Some(identity.id()));
    assert_eq!(peer_from_key_info(&info[..43]), None);
    let mut other = info;
    other[8] = 0x71;
    assert_eq!(peer_from_key_info(&other), None, "outro algoritmo");
    // Ponto de ordem pequena: assinaturas com ele valeriam para qualquer mensagem.
    let mut weak = [0; 32];
    weak[0] = 1;
    assert_eq!(peer_from_key_info(&public_key_info(&weak)), None);
}

#[test]
fn envelope_vai_e_volta() {
    let identity = Identity::from_seed(&[1; 32]);
    let bytes = envelope::seal(&identity, &note());
    assert_eq!(envelope::open::<Note>(&bytes, &identity.id()), Ok(note()));
    assert_eq!(
        envelope::open_from_anyone::<Note>(&bytes),
        Ok((identity.id(), note()))
    );
    assert_eq!(envelope::claimed_signer(&bytes), Some(identity.id()));
}

#[test]
fn assinatura_de_um_fim_nao_serve_para_outro() {
    let identity = Identity::from_seed(&[1; 32]);
    let bytes = envelope::seal(&identity, &note());
    assert_eq!(
        envelope::open::<SameShape>(&bytes, &identity.id()),
        Err(EnvelopeError::BadSignature)
    );
}

#[test]
fn trocar_qualquer_bit_invalida() {
    let identity = Identity::from_seed(&[1; 32]);
    let bytes = envelope::seal(&identity, &note());
    for index in 0..bytes.len() {
        for bit in 0..8 {
            let mut changed = bytes.clone();
            changed[index] ^= 1 << bit;
            assert!(
                envelope::open::<Note>(&changed, &identity.id()).is_err(),
                "byte {index}, bit {bit}"
            );
        }
    }
}

#[test]
fn forma_alternativa_e_sobra_sao_recusadas() {
    let identity = Identity::from_seed(&[1; 32]);
    let bytes = envelope::seal(&identity, &note());
    let id = identity.id();

    let mut extra = bytes.clone();
    extra.push(0);
    assert_eq!(
        envelope::open::<Note>(&extra, &id),
        Err(EnvelopeError::Malformed)
    );

    // O mesmo COSE_Sign1 com a etiqueta 18 ou com a lista em tamanho indefinido é CBOR válido, e
    // ainda assim não é a forma do perfil.
    let mut tagged = vec![0xD2];
    tagged.extend_from_slice(&bytes);
    assert_eq!(
        envelope::open::<Note>(&tagged, &id),
        Err(EnvelopeError::Malformed)
    );
    let mut indefinite = bytes.clone();
    assert_eq!(indefinite[0], 0x84);
    indefinite[0] = 0x9F;
    indefinite.push(0xFF);
    assert_eq!(
        envelope::open::<Note>(&indefinite, &id),
        Err(EnvelopeError::Malformed)
    );

    assert_eq!(
        envelope::open::<Note>(&vec![0; envelope::MAX_ENVELOPE + 1], &id),
        Err(EnvelopeError::TooLarge)
    );
}

/// Conteúdo assinado de verdade, mas fora da forma canônica: chaves fora de ordem, repetidas,
/// desconhecidas ou inteiro em codificação longa.
#[test]
fn conteudo_fora_da_forma_canonica_e_recusado() {
    struct Raw(Vec<u8>);
    impl<C> Encode<C> for Raw {
        fn encode<W: minicbor::encode::Write>(
            &self,
            e: &mut minicbor::Encoder<W>,
            _: &mut C,
        ) -> Result<(), minicbor::encode::Error<W::Error>> {
            e.writer_mut()
                .write_all(&self.0)
                .map_err(minicbor::encode::Error::write)
        }
    }
    impl<'b, C> Decode<'b, C> for Raw {
        fn decode(
            _: &mut minicbor::Decoder<'b>,
            _: &mut C,
        ) -> Result<Self, minicbor::decode::Error> {
            Err(minicbor::decode::Error::message("só escreve"))
        }
    }
    impl Signed for Raw {
        const DOMAIN: &'static str = Note::DOMAIN;
    }

    let identity = Identity::from_seed(&[1; 32]);
    let open = |hexa: &str| {
        let bytes = envelope::seal(&identity, &Raw(hex(hexa)));
        envelope::open::<Note>(&bytes, &identity.id())
    };
    assert_eq!(
        open("a2 01 07 02 64 6f6cc3a1"),
        Ok(note()),
        "forma canônica"
    );
    for (why, hexa) in [
        ("fora de ordem", "a2 02 64 6f6cc3a1 01 07"),
        ("chave repetida", "a3 01 07 01 07 02 64 6f6cc3a1"),
        ("chave desconhecida", "a3 01 07 02 64 6f6cc3a1 03 00"),
        ("inteiro longo", "a2 01 1807 02 64 6f6cc3a1"),
        ("sobra", "a2 01 07 02 64 6f6cc3a1 00"),
        ("campo ausente", "a1 01 07"),
    ] {
        assert_eq!(open(hexa), Err(EnvelopeError::BadContent), "{why}");
    }
}

fn hex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    digits
        .chunks(2)
        .map(|c| {
            u8::from_str_radix(std::str::from_utf8(c).expect("texto"), 16).expect("hexadecimal")
        })
        .collect()
}
