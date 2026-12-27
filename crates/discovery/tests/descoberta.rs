//! Anúncio e procura por mDNS de verdade, dentro deste computador.

use std::collections::HashMap;
use std::time::Duration;

use kkvm_discovery::{Announcement, Browser, Found, Sighting, is_blocked};
use kkvm_net::Interface;

async fn next(browser: &mut Browser) -> Sighting {
    tokio::time::timeout(Duration::from_secs(10), browser.next())
        .await
        .expect("alguém aparece a tempo")
}

#[tokio::test]
async fn aparece_distingue_homonimos_e_some() {
    let here = Interface::loopback();
    let mut browser = Browser::start(&here).expect("procura");
    let first = Announcement::start(&here, "Sala", 20001, true).expect("anuncia");
    let second = Announcement::start(&here, "Sala", 20002, false).expect("anuncia");
    assert_ne!(first.instance(), second.instance());

    let mut found: HashMap<String, Found> = HashMap::new();
    while found.len() < 2 {
        if let Sighting::Found(one) = next(&mut browser).await {
            // Outros testes na mesma máquina também podem anunciar.
            if [first.instance(), second.instance()].contains(&one.instance.as_str()) {
                found.insert(one.instance.clone(), one);
            }
        }
    }
    for (announcement, port, pairing) in [(&first, 20001, true), (&second, 20002, false)] {
        assert_eq!(
            found[announcement.instance()],
            Found {
                instance: announcement.instance().into(),
                name: "Sala".into(),
                pairing,
                compatible: true,
                addresses: vec![([127, 0, 0, 1], port).into()],
            }
        );
    }

    let gone = first.instance().to_owned();
    first.stop().await;
    loop {
        match next(&mut browser).await {
            Sighting::Lost(instance) if instance == gone => break,
            Sighting::Lost(instance) => assert_ne!(instance, second.instance()),
            Sighting::Found(_) => {}
        }
    }
}

#[tokio::test]
async fn cada_anuncio_tem_outro_identificador() {
    let here = Interface::loopback();
    let mut seen = std::collections::HashSet::new();
    for _ in 0..4 {
        let one = Announcement::start(&here, "Sala", 20003, false).expect("anuncia");
        assert!(seen.insert(one.instance().to_owned()));
    }
}

#[test]
fn este_computador_deixa_falar_consigo_mesmo() {
    assert!(!is_blocked(&Interface::loopback()));
}
