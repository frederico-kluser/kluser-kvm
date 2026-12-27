//! S03: alterar destino, permissão, descrição, geração ou validade impede a ativação, e nada
//! repetido ou de outra sessão é aceito.

use std::time::Duration;

use kkvm_identity::{Identity, Moment};
use kkvm_signaling_protocol::{
    Agreement, EnvelopeError, Grants, Invited, Inviting, NegotiationError, Offering, RefusalReason,
    Reply, Route, Sdp, Seen, cancel, is_cancel,
};

const BOTH: Grants = Grants {
    input: true,
    video: true,
};
const INPUT: Grants = Grants {
    input: true,
    video: false,
};

fn at(seconds: u64) -> Moment {
    Moment {
        mono: Duration::from_secs(seconds),
        unix: 1_800_000_000 + seconds,
    }
}

struct World {
    a: Identity,
    b: Identity,
    other: Identity,
    seen: Seen,
}

impl World {
    fn new() -> Self {
        Self {
            a: Identity::from_seed(&[1; 32]),
            b: Identity::from_seed(&[2; 32]),
            other: Identity::from_seed(&[3; 32]),
            seen: Seen::default(),
        }
    }

    fn invite(&self, wants: Grants, now: Moment) -> (Inviting, Vec<u8>) {
        Inviting::new(&self.a, self.b.id(), wants, Route::LanOnly, now).expect("convite")
    }

    fn receive(&mut self, bytes: &[u8], now: Moment) -> Result<Invited, NegotiationError> {
        let trusted = self.a.id();
        Invited::open(&self.b, bytes, |id| *id == trusted, &mut self.seen, now)
    }

    /// Leva a negociação até a proposta de A.
    fn until_offer(
        &mut self,
        allow: Grants,
    ) -> (Offering, Vec<u8>, kkvm_signaling_protocol::AwaitingOffer) {
        let (inviting, invite) = self.invite(BOTH, at(0));
        let invited = self.receive(&invite, at(1)).expect("válido");
        let (awaiting, grant) = invited.grant(&self.b, allow, at(20)).expect("autoriza");
        let Reply::Granted(granted) = inviting.reply(&self.a, &grant, at(21)).expect("lê") else {
            panic!("esperava autorização");
        };
        assert_eq!(granted.grants(), allow);
        let (offering, offer) = granted.offer(&self.a, 77, sdp("de A")).expect("propõe");
        (offering, offer, awaiting)
    }
}

fn sdp(text: &str) -> Sdp {
    Sdp(text.into())
}

#[test]
fn acordo_completo_e_igual_nas_duas_pontas() {
    let mut w = World::new();
    let (offering, offer, awaiting) = w.until_offer(INPUT);
    let offered = awaiting.offer(&w.b, &offer, at(22)).expect("proposta");
    assert_eq!(offered.agreement().remote, sdp("de A"));
    let (on_b, answer) = offered.answer(&w.b, sdp("de B")).expect("responde");
    let on_a = offering.answer(&w.a, &answer, at(23)).expect("fecha");

    let expected = |peer, remote: &str| Agreement {
        session: on_a.session,
        peer,
        generation: 77,
        grants: INPUT,
        route: Route::LanOnly,
        remote: sdp(remote),
    };
    assert_eq!(on_a, expected(w.b.id(), "de B"));
    assert_eq!(on_b, expected(w.a.id(), "de A"));
}

#[test]
fn recusa_chega_com_motivo_e_nao_vira_autorizacao() {
    let mut w = World::new();
    let (inviting, invite) = w.invite(BOTH, at(0));
    let invited = w.receive(&invite, at(1)).expect("válido");
    let refusal = invited.refuse(&w.b, RefusalReason::Declined);
    assert!(matches!(
        inviting.reply(&w.a, &refusal, at(2)),
        Ok(Reply::Refused(RefusalReason::Declined))
    ));
}

#[test]
fn convite_so_vale_para_o_destino_pareado_recente_e_uma_vez() {
    let mut w = World::new();
    let (_, invite) = w.invite(BOTH, at(0));

    let a = w.a.id();
    let elsewhere = Invited::open(
        &w.other,
        &invite,
        |id| *id == a,
        &mut Seen::default(),
        at(1),
    );
    assert_eq!(elsewhere.err(), Some(NegotiationError::WrongDestination));
    let stranger = Invited::open(&w.b, &invite, |_| false, &mut Seen::default(), at(1));
    assert_eq!(stranger.err(), Some(NegotiationError::UnknownPeer));

    assert_eq!(
        w.receive(&invite, at(400)).err(),
        Some(NegotiationError::Expired)
    );
    let mut early = at(0);
    early.unix -= 1_000;
    assert_eq!(
        w.receive(&invite, early).err(),
        Some(NegotiationError::ClockMismatch)
    );

    assert!(w.receive(&invite, at(1)).is_ok());
    assert_eq!(
        w.receive(&invite, at(2)).err(),
        Some(NegotiationError::WrongSession),
        "repetido"
    );
}

#[test]
fn quem_recebe_nunca_concede_mais_do_que_foi_pedido() {
    let mut w = World::new();
    let (inviting, invite) = w.invite(INPUT, at(0));
    let invited = w.receive(&invite, at(1)).expect("válido");
    let (_, grant) = invited.grant(&w.b, BOTH, at(2)).expect("autoriza");
    let Ok(Reply::Granted(granted)) = inviting.reply(&w.a, &grant, at(3)) else {
        panic!("esperava autorização");
    };
    assert_eq!(granted.grants(), INPUT);

    let (_, invite) = w.invite(INPUT, at(10));
    let invited = w.receive(&invite, at(11)).expect("válido");
    let video_only = Grants {
        input: false,
        video: true,
    };
    assert_eq!(
        invited.grant(&w.b, video_only, at(12)).err(),
        Some(NegotiationError::Permissions)
    );
}

/// Uma mensagem legítima de outra sessão, entre os mesmos computadores, não se encaixa nesta.
#[test]
fn mensagens_de_outra_sessao_nao_encaixam() {
    let mut w = World::new();
    let (offering_1, offer_1, awaiting_1) = w.until_offer(BOTH);
    let (offering_2, _offer_2, awaiting_2) = w.until_offer(BOTH);
    assert_eq!(
        awaiting_2.offer(&w.b, &offer_1, at(22)).err(),
        Some(NegotiationError::WrongSession)
    );
    let offered_1 = awaiting_1.offer(&w.b, &offer_1, at(22)).expect("a certa");
    let (_, answer_1) = offered_1.answer(&w.b, sdp("de B")).expect("responde");
    assert_eq!(
        offering_2.answer(&w.a, &answer_1, at(23)).err(),
        Some(NegotiationError::WrongSession)
    );
    assert!(offering_1.answer(&w.a, &answer_1, at(23)).is_ok());
}

/// Todo byte da proposta e da resposta está sob assinatura: descrição, certificado, candidatos,
/// geração, permissões e destino.
#[test]
fn alterar_qualquer_byte_impede() {
    let bits = |bytes: &[u8]| {
        (0..bytes.len())
            .map(|i| {
                let mut changed = bytes.to_vec();
                changed[i] ^= 0x01;
                changed
            })
            .collect::<Vec<_>>()
    };
    let mut w = World::new();
    let (_, invite) = w.invite(BOTH, at(0));
    for changed in bits(&invite) {
        assert!(w.receive(&changed, at(1)).is_err());
    }
    let (_, offer, _) = w.until_offer(BOTH);
    for changed in bits(&offer) {
        // Cada tentativa consome a espera, então a negociação é refeita até este ponto.
        let (_, _, awaiting) = w.until_offer(BOTH);
        assert!(awaiting.offer(&w.b, &changed, at(22)).is_err());
    }
}

#[test]
fn prazo_curto_entre_autorizar_e_conectar() {
    let mut w = World::new();
    let (offering, offer, awaiting) = w.until_offer(BOTH);
    let offered = awaiting.offer(&w.b, &offer, at(49)).expect("no limite");
    let (_, answer) = offered.answer(&w.b, sdp("de B")).expect("responde");
    assert_eq!(
        offering.answer(&w.a, &answer, at(51)).err(),
        Some(NegotiationError::Expired)
    );
    let (_, offer, awaiting) = w.until_offer(BOTH);
    assert_eq!(
        awaiting.offer(&w.b, &offer, at(50)).err(),
        Some(NegotiationError::Expired)
    );
}

#[test]
fn descricao_vazia_ou_enorme_e_recusada_e_nunca_aparece_em_registro() {
    let mut w = World::new();
    let (inviting, invite) = w.invite(BOTH, at(0));
    let invited = w.receive(&invite, at(1)).expect("válido");
    let (_, grant) = invited.grant(&w.b, BOTH, at(2)).expect("autoriza");
    let Ok(Reply::Granted(granted)) = inviting.reply(&w.a, &grant, at(3)) else {
        panic!("esperava autorização");
    };
    let huge = Sdp("x".repeat(kkvm_signaling_protocol::MAX_SDP + 1));
    assert_eq!(
        granted.offer(&w.a, 1, huge).err(),
        Some(NegotiationError::Description)
    );
    let shown = format!("{:?}", sdp("candidate:1 1 udp 1 192.0.2.7 5000 typ host"));
    assert!(!shown.contains("192.0.2.7"), "{shown}");
}

#[test]
fn desistencia_so_vale_do_par_e_para_a_sessao() {
    let w = World::new();
    let (inviting, _) = w.invite(BOTH, at(0));
    let session = inviting.session();
    let bytes = cancel(&w.a, w.b.id(), session);
    assert!(is_cancel(&w.b, &w.a.id(), session, &bytes));
    assert!(
        !is_cancel(&w.other, &w.a.id(), session, &bytes),
        "outro destino"
    );
    assert!(
        !is_cancel(&w.b, &w.other.id(), session, &bytes),
        "outro remetente"
    );
    let (another, _) = w.invite(BOTH, at(0));
    assert!(
        !is_cancel(&w.b, &w.a.id(), another.session(), &bytes),
        "outra sessão"
    );
}

#[test]
fn autorizacao_de_terceiro_nao_serve() {
    let mut w = World::new();
    let (inviting, _) = w.invite(BOTH, at(0));
    // O terceiro recebe um convite próprio e tenta usar a autorização dele no lugar da de B.
    let (_, invite) =
        Inviting::new(&w.a, w.other.id(), BOTH, Route::LanOnly, at(0)).expect("convite");
    let a = w.a.id();
    let invited =
        Invited::open(&w.other, &invite, |id| *id == a, &mut w.seen, at(1)).expect("válido");
    let (_, grant) = invited.grant(&w.other, BOTH, at(2)).expect("autoriza");
    assert_eq!(
        inviting.reply(&w.a, &grant, at(3)).err(),
        Some(NegotiationError::Envelope(EnvelopeError::WrongSigner))
    );
}
