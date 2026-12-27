//! As duas pontas do ensaio de descoberta de ci/descoberta.sh.
//! Só aceita a interface isolada do laboratório e portas reservadas pelo ensaio.
use std::io::Read;
use std::net::IpAddr;
use std::time::Duration;

use kkvm_discovery::{Announcement, Browser, Sighting};
use kkvm_net::Interface;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let mut args = std::env::args().skip(1);
    let role = args.next().expect("papel");
    let side = match args.next().as_deref() {
        Some("1") => 1,
        Some("2") => 2,
        _ => panic!("ponta"),
    };
    let port: u16 = args.next().expect("porta").parse().expect("número");
    assert!((20001..=20030).contains(&port) && args.next().is_none());
    let address = |n| IpAddr::from([192, 0, 2, n]);
    let cards = Interface::list();
    let [here] = cards.as_slice() else {
        panic!("rede fora do laboratório")
    };
    assert_eq!(here.name, "kkvm0");
    assert!(here.subnets.iter().all(|s| s.address == address(side)));
    match role.as_str() {
        "anunciar" => {
            let ad = Announcement::start(here, "Sala", port, false).expect("anúncio");
            // O coordenador fecha o canal ao encontrar o par ou esgotar o prazo.
            let _ = std::io::stdin().read_exact(&mut [0]);
            ad.stop().await;
        }
        "procurar" => {
            let mut browser = Browser::start(here).expect("busca");
            let found = async {
                loop {
                    if let Sighting::Found(peer) = browser.next().await
                        && peer.compatible
                        && peer.name == "Sala"
                        && !peer.pairing
                        && peer.addresses == [(address(3 - side), port).into()]
                    {
                        break;
                    }
                }
            };
            if tokio::time::timeout(Duration::from_secs(6), found)
                .await
                .is_err()
            {
                std::process::exit(2);
            }
        }
        _ => panic!("use ci/descoberta.sh"),
    }
}
