//! S02: confiança só com as duas confirmações, presa à chave e com prazo.

use std::time::Duration;

use kkvm_identity::envelope::{self, EnvelopeError};
use kkvm_identity::{Identity, Moment};
use kkvm_pairing::{
    Card, LanGrant, Pairing, PairingError, Peer, SafetyNumber, StoreError, TrustStore,
    accept_offline, card_from_text, card_to_text, clean_nickname,
};

fn at(seconds: u64) -> Moment {
    Moment {
        mono: Duration::from_secs(seconds),
        unix: 1_800_000_000 + seconds,
    }
}

struct Side {
    identity: Identity,
    card: Vec<u8>,
}

impl Side {
    fn new(seed: u8, nickname: &str, now: Moment) -> Self {
        let identity = Identity::from_seed(&[seed; 32]);
        let card = envelope::seal(&identity, &Card::new(nickname, None, now));
        Self { identity, card }
    }

    fn begin(&self, other: &Side, now: Moment) -> Result<Pairing, PairingError> {
        Pairing::begin(&self.identity, &self.card, &other.card, now)
    }
}

#[test]
fn os_dois_lados_veem_o_mesmo_numero_e_confiam_juntos() {
    let (a, b) = (Side::new(1, "Mesa", at(0)), Side::new(2, "Sala", at(0)));
    let mut on_a = a.begin(&b, at(1)).expect("ficha de B");
    let mut on_b = b.begin(&a, at(1)).expect("ficha de A");
    assert_eq!(on_a.number(), on_b.number());
    assert_eq!(on_a.number().to_string().len(), 60 + 11);

    let from_a = on_a
        .decide_here(&a.identity, true, at(5))
        .expect("confirma");
    assert!(on_a.finish(at(5)).is_none(), "um lado só não basta");
    on_b.decided_there(&b.identity, &from_a, at(6))
        .expect("de A");
    assert!(on_b.finish(at(6)).is_none(), "falta a pessoa em B");
    let from_b = on_b
        .decide_here(&b.identity, true, at(7))
        .expect("confirma");
    on_a.decided_there(&a.identity, &from_b, at(8))
        .expect("de B");

    let peer = on_a.finish(at(8)).expect("completo em A");
    assert_eq!((peer.id, peer.nickname.as_str()), (b.identity.id(), "Sala"));
    assert_eq!(
        on_b.finish(at(8)).expect("completo em B").id,
        a.identity.id()
    );
}

#[test]
fn recusa_prazo_e_mensagem_de_outro_pareamento_impedem() {
    let (a, b) = (Side::new(1, "Mesa", at(0)), Side::new(2, "Sala", at(0)));
    let mut on_a = a.begin(&b, at(0)).expect("ficha");
    let mut on_b = b.begin(&a, at(0)).expect("ficha");

    let refusal = on_b.decide_here(&b.identity, false, at(1)).expect("recusa");
    assert_eq!(
        on_a.decided_there(&a.identity, &refusal, at(2)),
        Err(PairingError::Refused)
    );
    assert!(on_a.finish(at(2)).is_none());

    // Uma confirmação antiga, entre as mesmas chaves e com outra ficha, não vale para esta.
    let newer = Side::new(1, "Mesa", at(3));
    let mut again = newer.begin(&b, at(3)).expect("ficha");
    let old = on_b
        .decide_here(&b.identity, true, at(3))
        .expect("confirma a antiga");
    assert_eq!(
        again.decided_there(&newer.identity, &old, at(4)),
        Err(PairingError::WrongPairing)
    );

    // Confirmação de um terceiro.
    let c = Side::new(3, "Intruso", at(0));
    let mut on_c = c.begin(&a, at(0)).expect("ficha");
    let forged = on_c.decide_here(&c.identity, true, at(1)).expect("assina");
    assert_eq!(
        on_a.decided_there(&a.identity, &forged, at(2)),
        Err(PairingError::Invalid(EnvelopeError::WrongSigner))
    );

    assert_eq!(
        on_a.decide_here(&a.identity, true, at(120)).err(),
        Some(PairingError::Expired)
    );
}

#[test]
fn ficha_vencida_futura_propria_ou_alterada_e_recusada() {
    let (a, b) = (Side::new(1, "Mesa", at(0)), Side::new(2, "Sala", at(0)));
    assert_eq!(a.begin(&b, at(241)).err(), Some(PairingError::Expired));
    assert_eq!(a.begin(&a, at(0)).err(), Some(PairingError::Myself));

    let future = Side::new(2, "Sala", at(1_000));
    assert_eq!(
        a.begin(&future, at(0)).err(),
        Some(PairingError::ClockMismatch)
    );

    let mut changed = Side::new(2, "Sala", at(0));
    let last = changed.card.len() - 1;
    changed.card[last] ^= 1;
    assert!(matches!(
        a.begin(&changed, at(0)),
        Err(PairingError::Invalid(_))
    ));
}

#[test]
fn numero_muda_com_qualquer_chave_e_nao_depende_da_ordem() {
    let id = |seed| Identity::from_seed(&[seed; 32]).id();
    let number = SafetyNumber::between(&id(1), &id(2));
    assert_eq!(number, SafetyNumber::between(&id(2), &id(1)));
    assert_ne!(number, SafetyNumber::between(&id(1), &id(3)));
    // Vetor fixo: se mudar, computadores em versões diferentes mostrariam números diferentes.
    assert_eq!(
        number.to_string(),
        include_str!("../../../fixtures/signaling/numero-de-seguranca.txt").trim()
    );
}

#[test]
fn ficha_por_texto_vai_e_volta() {
    let a = Side::new(1, "Mesa", at(0));
    let text = card_to_text(&a.card);
    assert_eq!(
        card_from_text(&format!("  {text}\n")).expect("texto"),
        a.card
    );
    for wrong in ["", "https://example.com", "kluserkvm1:@@@", &text[1..]] {
        assert_eq!(
            card_from_text(wrong),
            Err(PairingError::NotACard),
            "{wrong}"
        );
    }
}

#[test]
fn troca_por_arquivo_exige_a_confirmacao_local() {
    let (a, b) = (Side::new(1, "Mesa", at(0)), Side::new(2, "Sala", at(0)));
    let mut on_a = a.begin(&b, at(0)).expect("ficha");
    assert!(accept_offline(&on_a, at(1)).is_err());
    on_a.decide_here(&a.identity, true, at(1))
        .expect("confirma");
    assert_eq!(
        accept_offline(&on_a, at(2)).expect("par").id,
        b.identity.id()
    );
    assert_eq!(
        accept_offline(&on_a, at(121)).err(),
        Some(PairingError::Expired)
    );
}

#[test]
fn apelido_nao_engana_a_tela() {
    assert_eq!(
        clean_nickname("  Mesa \n do\tescritório "),
        Some("Mesa do escritório".into())
    );
    assert_eq!(
        clean_nickname("abc\u{202E}cba\u{200B}"),
        Some("abccba".into())
    );
    assert_eq!(clean_nickname("\u{200B}\n"), None);
    assert_eq!(clean_nickname(&"x".repeat(99)).map(|n| n.len()), Some(40));
}

fn peer(seed: u8, nickname: &str) -> Peer {
    Peer {
        id: Identity::from_seed(&[seed; 32]).id(),
        nickname: nickname.into(),
        hint: Some("10.1.2.3:19446".parse().expect("endereço")),
        paired_at: 1_800_000_000,
    }
}

#[test]
fn registro_guarda_por_chave_e_nome_repetido_nao_substitui() {
    let folder = tempfile::tempdir().expect("pasta");
    let path = folder.path().join("sub/pares.json");
    let me = Identity::from_seed(&[9; 32]).id();

    let mut store = TrustStore::open(&path, me).expect("vazio");
    store.add(peer(1, "Notebook")).expect("grava");
    assert!(store.name_taken("notebook", &peer(2, "").id));
    assert!(!store.name_taken("Notebook", &peer(1, "").id));
    store.add(peer(2, "Notebook")).expect("grava");
    assert_eq!(store.iter().count(), 2);

    let reread = TrustStore::open(&path, me).expect("relê");
    assert_eq!(reread.get(&peer(1, "").id), Some(&peer(1, "Notebook")));
    assert_eq!(reread.iter().count(), 2);

    assert!(store.forget(&peer(1, "").id).expect("esquece"));
    assert!(!store.forget(&peer(1, "").id).expect("já esquecido"));
    let reread = TrustStore::open(&path, me).expect("relê");
    assert!(reread.get(&peer(1, "").id).is_none());

    // Outra identidade não herda a confiança.
    let other = Identity::from_seed(&[8; 32]).id();
    assert_eq!(
        TrustStore::open(&path, other).expect("abre").iter().count(),
        0
    );

    std::fs::write(&path, "{}").expect("estraga");
    assert!(matches!(
        TrustStore::open(&path, me),
        Err(StoreError::Corrupted)
    ));
    assert_eq!(std::fs::read_to_string(&path).expect("continua lá"), "{}");
}

/// Se o disco recusa, a memória também não muda: esquecer um par não pode parecer feito e voltar no
/// próximo início.
#[test]
fn falha_de_gravacao_nao_diverge_da_memoria() {
    let folder = tempfile::tempdir().expect("pasta");
    let path = folder.path().join("pares.json");
    let me = Identity::from_seed(&[9; 32]).id();
    let mut store = TrustStore::open(&path, me).expect("vazio");
    store.add(peer(1, "Mesa")).expect("grava");

    // Uma pasta no lugar do arquivo temporário faz a gravação falhar em qualquer sistema.
    std::fs::create_dir(path.with_extension("parcial")).expect("cria");
    assert!(store.forget(&peer(1, "").id).is_err());
    assert!(store.add(peer(2, "Sala")).is_err());
    assert_eq!(store.iter().count(), 1);
    assert!(store.get(&peer(1, "").id).is_some());
}

#[test]
fn acesso_local_exige_o_par_e_o_dono_e_preserva_a_escolha_do_monitor() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("pares.json");
    let owner = peer(9, "").id;
    let open = || TrustStore::open(&path, owner).unwrap();
    let mut store = open();
    let a = peer(1, "Mesa");
    let b = peer(2, "Mesa");
    let input = Some(LanGrant {
        input: true,
        monitor: None,
    });
    let video = Some(LanGrant {
        input: true,
        monitor: Some([7; 16]),
    });
    assert!(!store.set_lan_grant(&a.id, input).unwrap());
    store.add(a.clone()).unwrap();
    store.add(b.clone()).unwrap();

    // O formato antigo continua válido, sem nenhuma autorização implícita.
    assert!(!std::fs::read_to_string(&path).unwrap().contains("\"lan\""));
    assert_eq!(open().lan_grant(&a.id), None);
    assert!(store.set_lan_grant(&a.id, input).unwrap());
    assert!(!store.set_lan_grant(&a.id, input).unwrap());
    assert_eq!(open().lan_grant(&a.id), input);
    assert!(store.set_lan_grant(&a.id, video).unwrap());
    assert!(store.set_nickname(&a.id, "  Mesa   A ").unwrap());
    assert!(
        store
            .set_hint(&a.id, "[::1]:19446".parse().unwrap())
            .unwrap()
    );
    drop(store);

    let mut store = open();
    assert_eq!(store.get(&a.id).unwrap().nickname, "Mesa A");
    assert_eq!(store.lan_grant(&a.id), video);
    assert_eq!(store.lan_grant(&b.id), None);
    let other = TrustStore::open(&path, peer(8, "").id).unwrap();
    assert_eq!(other.lan_grant(&a.id), None);
    assert!(store.set_lan_grant(&a.id, input).unwrap());
    assert_eq!(open().lan_grant(&a.id), input);
    assert!(store.set_lan_grant(&a.id, None).unwrap());
    assert!(!store.set_lan_grant(&a.id, None).unwrap());
    assert_eq!(open().lan_grant(&a.id), None);
}

#[test]
fn reparear_a_mesma_chave_nao_restaura_o_acesso() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("pares.json");
    let open = || TrustStore::open(&path, peer(9, "").id).unwrap();
    let mut store = open();
    let a = peer(1, "Mesa");
    store.add(a.clone()).unwrap();
    for forget in [false, true] {
        let grant = LanGrant {
            input: true,
            monitor: None,
        };
        store.set_lan_grant(&a.id, Some(grant)).unwrap();
        if forget {
            assert!(store.forget(&a.id).unwrap());
            assert_eq!(open().lan_grant(&a.id), None);
        }
        store.add(a.clone()).unwrap();
        assert_eq!(store.lan_grant(&a.id), None);
        assert_eq!(open().lan_grant(&a.id), None);
    }
}

#[test]
fn falha_de_disco_nao_concede_e_bloqueia_ate_salvar_a_revogacao() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("pares.json");
    let partial = path.with_extension("parcial");
    let open = || TrustStore::open(&path, peer(9, "").id).unwrap();
    let mut store = open();
    let a = peer(1, "Mesa");
    let input = Some(LanGrant {
        input: true,
        monitor: None,
    });
    store.add(a.clone()).unwrap();
    std::fs::create_dir(&partial).unwrap();
    assert!(store.set_lan_grant(&a.id, input).is_err());
    assert_eq!(store.lan_grant(&a.id), None);
    assert_eq!(open().lan_grant(&a.id), None);

    std::fs::remove_dir(&partial).unwrap();
    store.set_lan_grant(&a.id, input).unwrap();
    std::fs::create_dir(&partial).unwrap();
    assert!(matches!(
        store.set_lan_grant(&a.id, None),
        Err(StoreError::RevocationPending)
    ));
    assert_eq!(store.lan_grant(&a.id), None);
    assert_eq!(open().lan_grant(&a.id), input, "o disco ainda não mudou");
    std::fs::remove_dir(&partial).unwrap();
    assert!(store.set_lan_grant(&a.id, None).unwrap());
    assert_eq!(open().lan_grant(&a.id), None);
}

#[test]
fn registro_ambiguo_ou_monitor_invalido_impedem_acesso() {
    use serde_json::{Value, json};
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("pares.json");
    let owner = peer(9, "").id;
    let mut store = TrustStore::open(&path, owner).unwrap();
    let a = peer(1, "Mesa");
    store.add(a.clone()).unwrap();
    let invalid = LanGrant {
        input: true,
        monitor: Some([0; 16]),
    };
    assert!(store.set_lan_grant(&a.id, Some(invalid)).is_err());
    assert_eq!(store.lan_grant(&a.id), None);
    let mut file: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let check = |data: &Value| {
        std::fs::write(&path, data.to_string()).unwrap();
        assert!(matches!(
            TrustStore::open(&path, owner),
            Err(StoreError::Corrupted)
        ));
    };
    for bad in [
        json!({}),
        json!("all"),
        json!({"monitor": [1, 2]}),
        json!({"monitor": vec![0u8; 16]}),
    ] {
        file["peers"][0]["lan"] = bad;
        check(&file);
    }
    file["peers"][0]["lan"] = json!("input");
    let duplicate = file["peers"][0].clone();
    file["peers"].as_array_mut().unwrap().push(duplicate);
    check(&file);
}
