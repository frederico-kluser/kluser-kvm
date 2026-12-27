//! P04 e F05: as três vias, o que acontece quando algo foge do combinado, e nada fora da cerca.

mod comum;

use std::time::{Duration, Instant};

use comum::{A, B, Pair, lan, settings};
use kkvm_lab::Conditions;
use kkvm_transport::{Down, Fence, Link, LinkError, LinkEvent, SendError, Sent, Settings, Subnet};
use kkvm_wire::{Lane, MAX_PACKET};

const MS: Duration = Duration::from_millis(1);

#[test]
fn conecta_e_entrega_nas_tres_vias_nos_dois_sentidos() {
    let mut pair = Pair::connected(1, Conditions::default());
    assert!(pair.now() < MS * 500, "levou {:?}", pair.now());
    for lane in Lane::ALL {
        assert_eq!(pair.send_a(lane, b"de A"), Ok(Sent::Queued));
        assert_eq!(pair.send_b(lane, b"de B"), Ok(Sent::Queued));
    }
    pair.run(MS * 50);
    let mut from_a: Vec<_> = pair.b.packets().map(|(_, lane, b)| (lane, b)).collect();
    from_a.sort_by_key(|(lane, _)| *lane as u8);
    assert_eq!(from_a, Lane::ALL.map(|l| (l, b"de A".to_vec())));
    assert_eq!(pair.a.packets().count(), 3);
    assert_eq!(pair.a.link.route(), Some((A, B)));
    assert_eq!(pair.b.link.route(), Some((B, A)));
}

#[test]
fn encerrar_avisa_o_outro_lado_sem_esperar_o_prazo() {
    let mut pair = Pair::connected(1, Conditions::default());
    let start = pair.now();
    pair.a.link.close();
    pair.run_until(MS * 1000, |p| p.b.down().is_some());
    assert_eq!(pair.a.down(), Some(Down::Local));
    assert_eq!(pair.b.down(), Some(Down::Remote));
    assert!(pair.now() - start < MS * 100, "{:?}", pair.now() - start);
    assert_eq!(pair.send_a(Lane::Input, b"x"), Err(SendError::NotUp));
}

/// Quando o SCTP desiste de uma mensagem, ele avisa o par a cada confirmação que chega, e cada aviso pede outra
/// confirmação na hora. Com uma fila na rede, esse vaivém se sustentava sozinho e tomava a vazão toda.
#[test]
fn uma_fila_nao_poe_a_pilha_a_conversar_sozinha() {
    let slow = |bandwidth| Conditions {
        bandwidth: Some(bandwidth),
        queue: MS * 200,
        ..Conditions::default()
    };
    let mut pair = Pair::connected(1, slow(4_000_000));
    pair.share_air();
    // Um mouse de 1000 Hz. Devolve os bytes por milissegundo, nos dois sentidos.
    let moves = |pair: &mut Pair, time: u32| {
        let before = pair.a.data_bytes + pair.b.data_bytes;
        for _ in 0..time {
            let _ = pair.send_a(Lane::Motion, &[0; 48]);
            pair.run(MS);
        }
        (pair.a.data_bytes + pair.b.data_bytes - before) / u64::from(time)
    };
    let usual = moves(&mut pair, 2_000);
    pair.set(slow(100_000));
    moves(&mut pair, 300);
    pair.set(slow(4_000_000));
    let after: Vec<_> = (0..20).map(|_| moves(&mut pair, 100)).collect();
    let worst = after.iter().max().copied().unwrap_or_default();
    assert!(worst < usual * 3, "de {usual} para {after:?}");
}

/// As três vias são da entrada e dos avisos: um quadro da tela não passa por nenhuma, nem por engano.
#[test]
fn nenhuma_via_leva_mais_do_que_um_pacote() {
    for lane in Lane::ALL {
        let mut pair = Pair::connected(1, Conditions::default());
        assert_eq!(pair.send_b(lane, &[7; MAX_PACKET]), Ok(Sent::Queued));
        pair.run(MS * 50);
        assert_eq!(pair.a.packets().count(), 1);
        let sent = pair.send_b(lane, &[7; MAX_PACKET + 1]);
        assert_eq!(sent, Err(SendError::TooBig));
        assert_eq!(pair.b.down(), Some(Down::Malformed));
        pair.run(MS * 50);
        assert_eq!(pair.a.packets().count(), 0);
    }
}

/// Executar ensaios demorados antes da perda não deve consumir o prazo da abertura.
#[test]
fn cada_par_comeca_com_um_relogio_novo() {
    let first = Pair::new(1, Conditions::default());
    let before = Instant::now();
    let second = Pair::new(2, Conditions::default());
    assert!(second.instant() >= before);
    assert_eq!(second.now(), Duration::ZERO);
    assert_eq!(first.now(), Duration::ZERO);
}

/// Perder qualquer datagrama da abertura só atrasa. Cada lado fala assim que pode, como faz o programa, e o
/// outro recebe tudo, em ordem, depois de aberto.
#[test]
fn perder_um_datagrama_da_abertura_so_atrasa() {
    for to_a in [true, false] {
        let tried = (0..).take_while(|n| opens_without(to_a, *n)).count();
        assert!(tried >= 5, "a abertura tem só {tried} datagramas?");
    }
}

/// Abre sem um dos datagramas e confere o que cada lado recebeu. Devolve se o datagrama fazia parte da abertura.
fn opens_without(to_a: bool, n: usize) -> bool {
    let mut pair = Pair::new(1, Conditions::default());
    pair.lose(to_a, n);
    let (mut a_spoke, mut b_spoke) = (false, false);
    while !(a_spoke && b_spoke) && pair.now() < MS * 20_000 {
        pair.run_until(MS * 20_000, |p| {
            (p.a.is_up() && !a_spoke) || (p.b.is_up() && !b_spoke)
        });
        for text in [b"1", b"2"] {
            if pair.a.is_up() && !a_spoke {
                assert_eq!(pair.send_a(Lane::Input, text), Ok(Sent::Queued));
            }
            if pair.b.is_up() && !b_spoke {
                assert_eq!(pair.send_b(Lane::Input, text), Ok(Sent::Queued));
            }
        }
        (a_spoke, b_spoke) = (pair.a.is_up(), pair.b.is_up());
    }
    let lost = pair.has_lost();
    // Mais do que o prazo de quem espera uma confirmação.
    pair.run(MS * 1_000);
    for (name, end) in [("A", &pair.a), ("B", &pair.b)] {
        let events: Vec<_> = end.log.iter().map(|(_, e)| e).collect();
        let packet = |text: &[u8]| LinkEvent::Packet(Lane::Input, text.to_vec());
        assert_eq!(
            events,
            [&LinkEvent::Up, &packet(b"1"), &packet(b"2")],
            "{name}, sem o datagrama {n} para {}",
            if to_a { "A" } else { "B" }
        );
    }
    lost
}

/// O par usa a pilha diretamente e, depois de conectado, abre um canal que não foi combinado.
#[test]
fn canal_extra_encerra() {
    use str0m::channel::ChannelConfig;
    use str0m::net::{Protocol, Receive};
    use str0m::{Candidate, Event, Input, Output, Rtc};

    let start = Instant::now();
    let mut rogue = Rtc::builder()
        .set_crypto_provider(std::sync::Arc::new(str0m::crypto::from_feature_flags()))
        .set_dtls_version(str0m::config::DtlsVersion::Dtls13)
        .build(start);
    rogue
        .add_local_candidate(Candidate::host(A, Protocol::Udp).expect("candidato"))
        .expect("aceito");
    let mut api = rogue.sdp_api();
    let lanes = Lane::ALL.map(|lane| {
        api.add_channel_with_config(ChannelConfig {
            label: lane.label().into(),
            negotiated: Some(lane as u16),
            ..ChannelConfig::default()
        })
    });
    let (offer, pending) = api.apply().expect("há mudanças");
    let (mut link, answer) =
        Link::answer(&settings(B, lan(B)), &offer.to_sdp_string(), start).expect("resposta");
    let answer = str0m::change::SdpAnswer::from_sdp_string(&answer).expect("descrição");
    rogue
        .sdp_api()
        .accept_answer(pending, answer)
        .expect("aceita");

    let (mut opened, mut up, mut extra) = (0, false, false);
    for step in 0..2_000 {
        let now = start + MS * step;
        rogue.handle_input(Input::Timeout(now)).expect("tempo");
        loop {
            match rogue.poll_output().expect("saída") {
                Output::Timeout(_) => break,
                Output::Transmit(t) => link.receive(now, B, A, &t.contents),
                Output::Event(Event::ChannelOpen(..)) => opened += 1,
                Output::Event(_) => {}
            }
        }
        link.tick(now);
        while let Some(d) = link.transmit() {
            let input = Receive::new(Protocol::Udp, B, A, &d.bytes).expect("datagrama");
            rogue
                .handle_input(Input::Receive(now, input))
                .expect("entrada");
        }
        match link.event() {
            Some(LinkEvent::Up) => up = true,
            Some(LinkEvent::Down(why)) => {
                assert!(extra, "encerrou antes: {why:?}");
                assert_eq!(why, Down::ExtraChannel);
                return;
            }
            _ => {}
        }
        if opened == 3 && !up {
            // Enquanto não ouve o par, a conexão não está aberta.
            let mut health = rogue.channel(lanes[Lane::Health as usize]).expect("canal");
            health.write(true, b"oi").expect("escreve");
        }
        if up && opened == 3 && !extra {
            extra = true;
            rogue.direct_api().create_data_channel(ChannelConfig {
                label: "extra".into(),
                ..ChannelConfig::default()
            });
        }
    }
    panic!("o canal extra foi aceito");
}

/// Um receptor que para de confirmar não acumula comandos: a entrada encerra ao passar do limite, e o
/// movimento descarta amostras velhas.
#[test]
fn receptor_parado_nao_acumula() {
    let mut pair = Pair::connected(1, Conditions::default());
    pair.cut(true, true);
    let skipped = (0..500)
        .filter(|_| pair.send_a(Lane::Motion, &[0; 48]) == Ok(Sent::Skipped))
        .count();
    assert!(skipped > 300, "{skipped}");
    let accepted = (0..400)
        .take_while(|_| pair.send_a(Lane::Input, &[0; 48]).is_ok())
        .count();
    assert_eq!((accepted, pair.a.down()), (256, Some(Down::Overload)));
}

/// Uma transição sem confirmação encerra no mesmo prazo da sessão, e não no do SCTP, que é de minutos.
#[test]
fn transicao_sem_confirmacao_encerra_em_meio_segundo() {
    let mut pair = Pair::connected(1, Conditions::default());
    pair.cut(true, false);
    let sent = pair.now();
    pair.send_a(Lane::Input, b"tecla").expect("envia");
    pair.run_until(MS * 2000, |p| p.a.down().is_some());
    assert_eq!(pair.a.down(), Some(Down::Stalled));
    assert_eq!(pair.now() - sent, MS * 500);
    // Todas as cópias chegaram, e só uma foi entregue.
    assert!(pair.a.link.counters().repeated > 3);
    assert_eq!(pair.b.packets().count(), 1);
}

/// Digitação com perda: tudo chega, uma vez, em ordem e depressa.
#[test]
fn entrada_atravessa_uma_rede_que_perde() {
    let conditions = Conditions {
        delay: MS * 2,
        jitter: MS * 2,
        loss: 0.05,
        duplicate: 0.02,
        ..Conditions::default()
    };
    let mut pair = Pair::connected(3, conditions);
    let mut sent = Vec::new();
    for i in 0..500u32 {
        sent.push(pair.now());
        pair.send_a(Lane::Input, &i.to_le_bytes()).expect("envia");
        pair.run(MS * 40);
    }
    pair.run(MS * 400);
    let got: Vec<_> = pair.b.packets().collect();
    assert_eq!(got.len(), sent.len());
    for (i, (at, lane, bytes)) in got.iter().enumerate() {
        assert_eq!(
            (*lane, bytes.as_slice()),
            (Lane::Input, &(i as u32).to_le_bytes()[..])
        );
        assert!(*at - sent[i] < MS * 150, "{i}: {:?}", *at - sent[i]);
    }
}

#[test]
fn so_conecta_dentro_da_rede_escolhida() {
    let inside = settings(A, lan(A));
    // O par anuncia um endereço de outra rede.
    let elsewhere = "198.51.100.7:5000".parse().expect("endereço");
    let (offered, _) = Link::offer(&inside, Instant::now()).expect("proposta");
    let (_, offer) = Link::offer(&inside, Instant::now()).expect("proposta");
    let outside = settings(elsewhere, Fence::Open);
    let (_, answer) = Link::answer(&outside, &offer, Instant::now()).expect("responde");
    assert_eq!(
        offered.accept(&answer, Instant::now()).err(),
        Some(LinkError::NoRemotePath)
    );
    let (_, foreign) = Link::offer(&outside, Instant::now()).expect("proposta");
    assert_eq!(
        Link::answer(&settings(B, lan(B)), &foreign, Instant::now()).err(),
        Some(LinkError::NoRemotePath)
    );
}

/// Datagramas de fora da cerca não chegam à pilha, mesmo que imitem o tráfego da conexão.
#[test]
fn pacote_de_fora_e_recusado() {
    let mut pair = Pair::connected(1, Conditions::default());
    let before = pair.b.link.counters();
    let stolen = pair.sniff_from_a();
    let now = pair.instant();
    for from in ["198.51.100.7:5000", "10.0.0.255:5000", "10.0.0.9:53"] {
        let from = from.parse().expect("endereço");
        pair.b.link.receive(now, B, from, &stolen);
    }
    let after = pair.b.link.counters();
    assert_eq!(
        (after.received, after.refused),
        (before.received, before.refused + 3)
    );
    assert_eq!(pair.b.down(), None);
}

#[test]
fn descricao_com_secao_inesperada_e_recusada() {
    let (_, offer) = Link::offer(&settings(A, lan(A)), Instant::now()).expect("proposta");
    let with = |kind: &str| format!("{offer}m={kind} 9 UDP/TLS/RTP/SAVPF 111\r\n");
    // Nem a conexão que pode levar imagem aceita combiná-la aqui.
    for video in [false, true] {
        let mine = Settings {
            video,
            ..settings(B, lan(B))
        };
        assert!(Link::answer(&mine, &offer, Instant::now()).is_ok());
        for text in [&with("audio"), &with("video"), "v=0"] {
            assert_eq!(
                Link::answer(&mine, text, Instant::now()).err(),
                Some(LinkError::BadDescription),
                "{text}"
            );
        }
    }
}

#[test]
fn sem_endereco_local_nao_ha_conexao() {
    let mut none = settings(A, lan(A));
    none.paths.clear();
    assert_eq!(
        Link::offer(&none, Instant::now()).err(),
        Some(LinkError::NoLocalPath)
    );
}

/// O certificado do transporte está na descrição assinada. Quem intercepta a rede e tenta conectar com
/// outro certificado não passa.
#[test]
fn certificado_diferente_do_combinado_nao_conecta() {
    let mut pair = Pair::with_swapped_fingerprint(1);
    pair.run_until(MS * 8_000, |p| p.a.is_up() || p.b.is_up());
    assert!(!pair.a.is_up() && !pair.b.is_up());
}

#[test]
fn cem_conexoes_abrem_e_fecham() {
    for seed in 0..100 {
        let mut pair = Pair::connected(seed, Conditions::default());
        pair.b.link.close();
        pair.run_until(MS * 1000, |p| p.a.down().is_some());
        assert_eq!(pair.a.down(), Some(Down::Remote), "semente {seed}");
    }
}

#[test]
fn cerca_da_rede_local() {
    let fence = Fence::Lan(vec![
        Subnet {
            address: "10.0.0.1".parse().expect("ip"),
            prefix: 24,
        },
        Subnet {
            address: "fd00:1::1".parse().expect("ip"),
            prefix: 64,
        },
    ]);
    let allowed = |a: &str| fence.allows(a.parse().expect("endereço"));
    for yes in [
        "10.0.0.2:5000",
        "10.0.0.254:1024",
        "[fd00:1::2]:5000",
        "[::ffff:10.0.0.2]:5000",
    ] {
        assert!(allowed(yes), "{yes}");
    }
    for no in [
        "10.0.1.2:5000",    // outra rede
        "10.0.0.2:53",      // serviço do sistema
        "10.0.0.255:5000",  // difusão
        "10.0.0.0:5000",    // rede
        "10.0.0.1:5000",    // esta máquina
        "127.0.0.1:5000",   // interno
        "224.0.0.251:5353", // multicast
        "8.8.8.8:5000",     // internet
        "[fd00:2::2]:5000", // outra rede
        "[fe80::2]:5000",   // enlace, sem interface
        "0.0.0.0:5000",
        "255.255.255.255:5000",
    ] {
        assert!(!allowed(no), "{no}");
    }
    let local = |a: &str| Fence::Loopback.allows(a.parse().expect("endereço"));
    assert!(local("127.0.0.1:5000") && local("[::1]:5000"));
    assert!(!local("10.0.0.2:5000") && !local("127.0.0.1:80"));
    let open = |a: &str| Fence::Open.allows(a.parse().expect("endereço"));
    assert!(open("8.8.8.8:5000") && open("[2001:db8::1]:40000"));
    assert!(!open("127.0.0.1:5000") && !open("8.8.8.8:80") && !open("224.0.0.1:5000"));
    let relayed = Fence::Relayed(Box::new(Fence::Open));
    let relayed = |a: &str| relayed.allows(a.parse().expect("endereço"));
    assert!(relayed("8.8.8.8:5000") && !relayed("8.8.8.8:80") && !relayed("127.0.0.1:5000"));
    // Prefixos extremos não estouram a conta.
    let all = Subnet {
        address: "10.0.0.1".parse().expect("ip"),
        prefix: 0,
    };
    assert!(all.contains("192.0.2.1".parse().expect("ip")));
    let one = Subnet {
        address: "10.0.0.1".parse().expect("ip"),
        prefix: 32,
    };
    assert!(!one.contains("10.0.0.2".parse().expect("ip")));
}

#[test]
fn quem_nao_recebe_a_resposta_nao_envia() {
    let start = Instant::now();
    let (offered, offer) = Link::offer(&settings(A, lan(A)), start).expect("proposta");
    let (mut b, _) = Link::answer(&settings(B, lan(B)), &offer, start).expect("resposta");
    drop(offered);
    assert_eq!(b.send(start, Lane::Input, b"x"), Err(SendError::NotUp));
    assert_eq!(b.event(), None);
}
