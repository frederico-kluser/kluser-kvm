//! A conexão sobre soquetes de verdade, com as duas pontas neste computador.

use std::time::{Duration, Instant};

use kkvm_net::{Interface, Kind, Wire};
use kkvm_transport::{Down, LinkEvent, SendError};
use kkvm_wire::Lane;

async fn pair() -> (Wire, Wire) {
    let here = Interface::loopback();
    let (proposal, offer) = Wire::offer(&here, false).expect("proposta");
    let (mut b, answer) = Wire::answer(&here, false, &offer).expect("resposta");
    let mut a = proposal.accept(&answer).expect("aceita");
    let up = async { tokio::join!(a.next(), b.next()) };
    let up = tokio::time::timeout(Duration::from_secs(10), up).await;
    assert_eq!(up, Ok((LinkEvent::Up, LinkEvent::Up)));
    (a, b)
}

#[tokio::test]
async fn ida_e_volta_por_soquetes_reais() {
    let (mut a, mut b) = pair().await;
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
    let (mut a, mut b) = pair().await;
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
            assert_eq!(socket.ttl().unwrap_or(1), 1);
        }
        let elsewhere = "198.51.100.1".parse().expect("endereço");
        assert_eq!(interface.towards(elsewhere), None);
        assert!(interface.dial(elsewhere).is_err());
    }
}
