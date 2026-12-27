//! Confere o formato com os vetores de uma segunda implementação (`fixtures/signaling/gerar.py`).

use kkvm_identity::envelope::{EnvelopeError, Signed, open, seal};
use kkvm_identity::{Identity, PeerId, sha256};

use crate::messages::{Answer, Cancel, Grant, Invite, Offer, Refusal, RefusalReason, Route};

fn vectors() -> Vec<(&'static str, &'static str, Vec<u8>)> {
    include_str!("../../../fixtures/signaling/vetores.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            let mut fields = line.split(' ');
            let mut next = || fields.next().expect("três campos");
            let (name, expected, hex) = (next(), next(), next());
            let bytes = (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hexadecimal"))
                .collect();
            (name, expected, bytes)
        })
        .collect()
}

fn valid(name: &str) -> Vec<u8> {
    vectors()
        .into_iter()
        .find(|(n, expected, _)| *n == name && *expected == "ok")
        .expect("vetor presente")
        .2
}

/// Abre, e exige que assinar de novo produza os mesmos bytes.
fn both_ways<M: Signed>(name: &str, signer: &Identity) -> M {
    let bytes = valid(name);
    let message: M = open(&bytes, &signer.id()).expect(name);
    assert_eq!(seal(signer, &message), bytes, "{name}");
    message
}

#[test]
fn as_duas_implementacoes_concordam_byte_a_byte() {
    let (a, b) = (Identity::from_seed(&[1; 32]), Identity::from_seed(&[2; 32]));
    let session: [u8; 16] = std::array::from_fn(|i| i as u8);

    let invite: Invite = both_ways("convite", &a);
    assert_eq!((invite.protocol, invite.session.0), (1, session));
    assert_eq!((invite.to, invite.nonce), (b.id(), [0xA0; 32]));
    assert_eq!(
        (invite.route, invite.issued_at),
        (Route::LanOnly, 1_800_000_000)
    );

    let grant: Grant = both_ways("autorizacao", &b);
    assert_eq!((grant.to, grant.nonce), (a.id(), [0xB0; 32]));
    assert_eq!(grant.previous, sha256(&valid("convite")));

    let refusal: Refusal = both_ways("recusa", &b);
    assert_eq!(refusal.reason, RefusalReason::Declined);

    let offer: Offer = both_ways("proposta", &a);
    assert_eq!(offer.previous, sha256(&valid("autorizacao")));
    assert_eq!((offer.generation, offer.sdp.0.as_str()), (77, "v=0 de A"));

    let answer: Answer = both_ways("resposta", &b);
    assert_eq!(answer.previous, sha256(&valid("proposta")));
    assert_eq!((answer.generation, answer.sdp.0.as_str()), (77, "v=0 de B"));

    let cancel: Cancel = both_ways("desistencia", &a);
    assert_eq!((cancel.to, cancel.session.0), (b.id(), session));
}

#[test]
fn assinatura_correta_nao_basta() {
    let a: PeerId = Identity::from_seed(&[1; 32]).id();
    let mut checked = 0;
    for (name, why, bytes) in vectors() {
        if why == "ok" {
            continue;
        }
        assert_eq!(name, "convite");
        let expected = match why {
            "algoritmo-obsoleto" | "cabecalho-nao-protegido" => EnvelopeError::Malformed,
            "outra-chave-no-cabecalho" => EnvelopeError::WrongSigner,
            "outro-dominio" | "papel-trocado" => EnvelopeError::BadSignature,
            _ => EnvelopeError::BadContent,
        };
        assert_eq!(open::<Invite>(&bytes, &a).err(), Some(expected), "{why}");
        checked += 1;
    }
    assert_eq!(checked, 10);
}
