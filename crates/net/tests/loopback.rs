//! A conexão sobre soquetes de verdade, com as duas pontas neste computador.

use std::time::{Duration, Instant};

use kkvm_media::{Coded, Format};
use kkvm_net::{Interface, Kind, Wire};
use kkvm_transport::{Down, LinkEvent, Pace, SendError};
use kkvm_wire::Lane;

async fn pair(video: bool) -> (Wire, Wire) {
    let here = Interface::loopback();
    let (proposal, offer) = Wire::offer(&here, video).expect("proposta");
    let (mut b, answer) = Wire::answer(&here, video, &offer).expect("resposta");
    let mut a = proposal.accept(&answer).expect("aceita");
    let up = async { tokio::join!(a.next(), b.next()) };
    let up = tokio::time::timeout(Duration::from_secs(10), up).await;
    assert_eq!(up, Ok((LinkEvent::Up, LinkEvent::Up)));
    (a, b)
}

#[tokio::test]
async fn ida_e_volta_por_soquetes_reais() {
    let (mut a, mut b) = pair(false).await;
    let count = 200u32;
    let start = Instant::now();
    for i in 0..count {
        a.send(Lane::Input, &i.to_le_bytes()).expect("envia");
        // As duas pontas andam juntas, como em duas máquinas.
        loop {
            tokio::select! {
                event = b.next() => {
                    assert_eq!(event, LinkEvent::Packet(Lane::Input, i.to_le_bytes().to_vec()));
                    b.send(Lane::Health, &i.to_le_bytes()).expect("envia");
                }
                event = a.next() => {
                    assert_eq!(event, LinkEvent::Packet(Lane::Health, i.to_le_bytes().to_vec()));
                    break;
                }
            }
        }
    }
    println!("ida e volta média: {:?}", start.elapsed() / count);
    let (from, to) = a.route().expect("há caminho");
    assert!(from.ip().is_loopback() && to.ip().is_loopback());

    a.close();
    assert_eq!(a.next().await, LinkEvent::Down(Down::Local));
    let end = tokio::time::timeout(Duration::from_secs(5), b.next()).await;
    assert_eq!(end, Ok(LinkEvent::Down(Down::Remote)));
    assert_eq!(b.send(Lane::Input, b"x"), Err(SendError::NotUp));
}

/// Cancelar a espera, como um `select!` faz o tempo todo, não perde mensagens.
#[tokio::test]
async fn cancelar_a_espera_nao_perde_nada() {
    let (mut a, mut b) = pair(false).await;
    for i in 0..100u32 {
        a.send(Lane::Input, &i.to_le_bytes()).expect("envia");
    }
    let mut got = 0;
    let deadline = Instant::now() + Duration::from_secs(10);
    while got < 100 && Instant::now() < deadline {
        tokio::select! {
            biased;
            () = tokio::task::yield_now() => {}
            _ = a.next() => {}
        }
        if let Ok(event) = tokio::time::timeout(Duration::ZERO, b.next()).await {
            assert_eq!(
                event,
                LinkEvent::Packet(Lane::Input, (got as u32).to_le_bytes().to_vec())
            );
            got += 1;
        }
    }
    assert_eq!(got, 100);
}

/// Uma imagem de 1080p a 60 quadros por segundo passa por soquetes de verdade, sem segurar as teclas.
#[tokio::test]
async fn a_imagem_e_as_teclas_dividem_a_conexao() {
    const FRAMES: u32 = 120;
    let (mut a, mut b) = pair(true).await;
    let pace = Pace {
        first: 12_000_000,
        most: 20_000_000,
    };
    a.watch(1, Format::Vp8).expect("assiste");
    b.share(1, Format::Vp8, pace).expect("mostra");

    let mut clock = tokio::time::interval(Duration::from_micros(16_667));
    let (mut sent, mut room) = (0, true);
    let (mut seen, mut whole, mut keys) = (0, 0, 0);
    let deadline = Instant::now() + Duration::from_secs(20);
    while seen < FRAMES && Instant::now() < deadline {
        tokio::select! {
            _ = clock.tick() => {
                a.send(Lane::Input, b"tecla").expect("envia");
                if room && sent < FRAMES {
                    // Doze megabits por segundo. O primeiro bit diz se o quadro depende do anterior.
                    let mut bytes = vec![sent as u8; 25_000];
                    bytes[0] = u8::from(sent > 0);
                    bytes[1..5].copy_from_slice(&sent.to_be_bytes());
                    sent += 1;
                    room = b.show(&Coded {
                        key: sent == 1,
                        at: Instant::now(),
                        bytes: bytes.into(),
                    });
                }
            }
            event = b.next() => match event {
                LinkEvent::Room => room = true,
                LinkEvent::Packet(Lane::Input, _) => keys += 1,
                LinkEvent::Refresh | LinkEvent::Measure(_) => {}
                other => panic!("{other:?}"),
            },
            event = a.next() => match event {
                LinkEvent::Image {
                    frame, contiguous, ..
                } => {
                    let n = u32::from_be_bytes(frame.bytes[1..5].try_into().expect("número"));
                    assert!(n >= seen, "{n} depois de {seen}");
                    assert_eq!(frame.bytes.len(), 25_000);
                    whole += u32::from(contiguous && n == seen);
                    seen = n + 1;
                }
                other => panic!("{other:?}"),
            },
        }
    }
    assert_eq!(seen, FRAMES);
    // O próprio computador pode estar ocupado, mas quase tudo chega.
    assert!(whole > FRAMES * 9 / 10, "{whole} de {FRAMES}");
    assert!(keys > FRAMES / 2, "{keys} teclas");
}

#[test]
fn interfaces_deste_computador() {
    for interface in Interface::list() {
        assert_ne!(interface.kind, Kind::Loopback);
        assert!(!interface.label.is_empty());
        for subnet in &interface.subnets {
            assert!(!subnet.address.is_loopback());
            // Uma interface pode ter vários endereços na mesma rede. Qualquer um deles alcança o par.
            let mine = interface.towards(subnet.address).expect("alcance");
            assert!(subnet.contains(mine));
            // O endereço serve de verdade, e o soquete aceita ficar preso à interface.
            let socket = interface.udp(subnet.address).expect("soquete UDP");
            assert_eq!(socket.local_addr().expect("endereço").ip(), subnet.address);
            let socket = socket2::SockRef::from(&socket);
            let hops = if subnet.address.is_ipv4() {
                socket.ttl_v4()
            } else {
                socket.unicast_hops_v6()
            };
            assert_eq!(hops.expect("limite de saltos"), 1);
        }
        let elsewhere = "198.51.100.1".parse().expect("endereço");
        assert_eq!(interface.towards(elsewhere), None);
        assert!(interface.dial(elsewhere).is_err());
    }
}
