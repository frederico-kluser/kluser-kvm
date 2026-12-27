//! Duas instalações se encontram, se pareiam e negociam pela rede, sem internet e sem servidor.

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use kkvm_identity::{Identity, Moment, PeerId};
use kkvm_lan_signaling::{Admission, Client, Expect, Host, LanError, MAX_BODY, Request, Topic};
use kkvm_net::{Interface, Wire};
use kkvm_pairing::{Card, Pairing};
use kkvm_session::Grants;
use kkvm_signaling_protocol::{Invited, Inviting, Reply, Route, Sdp, Seen};
use kkvm_transport::LinkEvent;
use kkvm_wire::Lane;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const NOW: Moment = Moment {
    mono: Duration::from_secs(1),
    unix: 1_800_000_000,
};
const INPUT: Grants = Grants {
    input: true,
    video: false,
};

fn here() -> Interface {
    Interface::loopback()
}

fn receiving(me: &Identity, admission: &Admission) -> (Host, SocketAddr) {
    let host = Host::open(&here(), 0, me, admission.clone()).expect("abre");
    let address = host.addresses()[0];
    (host, address)
}

async fn next(host: &mut Host) -> Request {
    tokio::time::timeout(Duration::from_secs(10), host.next())
        .await
        .expect("a tempo")
        .expect("aberta")
}

/// Nada chega a quem recebe.
async fn silence(host: &mut Host) {
    let heard = tokio::time::timeout(Duration::from_millis(200), host.next()).await;
    assert!(
        heard.is_err(),
        "chegou {:?}",
        heard.map(|r| r.map(|r| r.topic))
    );
}

/// Tempo para o contato perceber que a conexão ociosa caiu. Antes disso, um pedido pode já ter saído, e
/// então ele não é repetido.
async fn noticed() {
    tokio::time::sleep(Duration::from_millis(100)).await;
}

async fn call(address: SocketAddr, me: &Identity, peer: PeerId) -> Result<Client, LanError> {
    Client::connect(&here(), address, me, Expect::Peer(peer)).await
}

#[tokio::test]
async fn convite_ate_a_conexao_sem_internet() {
    let (a, b) = (Identity::ephemeral(), Identity::ephemeral());
    let (mut host, address) = receiving(&b, &Admission::only([a.id()]));

    let controls = async {
        let mut client = call(address, &a, b.id()).await.expect("conecta");
        let (inviting, invite) = Inviting::new(&a, b.id(), INPUT, Route::LanOnly, NOW).unwrap();
        let reply = client.ask(Topic::Invite, invite).await.expect("resposta");
        let Reply::Granted(granted) = inviting.reply(&a, &reply, NOW).expect("confere") else {
            panic!("recusado");
        };
        let (proposal, sdp) = Wire::offer(&here(), false).expect("proposta");
        let (offering, offer) = granted.offer(&a, 1, Sdp(sdp)).unwrap();
        let answer = client.ask(Topic::Offer, offer).await.expect("resposta");
        let agreement = offering.answer(&a, &answer, NOW).expect("confere");
        assert_eq!(agreement.grants, INPUT);
        proposal.accept(&agreement.remote.0).expect("aceita")
    };
    let receives = async {
        let request = next(&mut host).await;
        assert_eq!((request.topic, request.from), (Topic::Invite, a.id()));
        let known = |peer: &PeerId| *peer == request.from;
        let invited = Invited::open(&b, &request.body, known, &mut Seen::default(), NOW).unwrap();
        let (awaiting, grant) = invited.grant(&b, INPUT, NOW).unwrap();
        request.reply.send(grant);

        let request = next(&mut host).await;
        assert_eq!((request.topic, request.from), (Topic::Offer, a.id()));
        let offered = awaiting.offer(&b, &request.body, NOW).expect("confere");
        let remote = offered.agreement().remote.0.clone();
        let (wire, sdp) = Wire::answer(&here(), false, &remote).expect("resposta");
        let (_, answer) = offered.answer(&b, Sdp(sdp)).unwrap();
        request.reply.send(answer);
        wire
    };
    let (mut wire_a, mut wire_b) = tokio::join!(controls, receives);
    let up = async { tokio::join!(wire_a.next(), wire_b.next()) };
    let up = tokio::time::timeout(Duration::from_secs(10), up).await;
    assert_eq!(up, Ok((LinkEvent::Up, LinkEvent::Up)));
    wire_a.send(Lane::Input, b"oi").expect("envia");
    let both = async {
        tokio::select! {
            event = wire_b.next() => event,
            _ = async { loop { wire_a.next().await; } } => unreachable!(),
        }
    };
    let got = tokio::time::timeout(Duration::from_secs(5), both).await;
    assert_eq!(got, Ok(LinkEvent::Packet(Lane::Input, b"oi".to_vec())));
}

#[tokio::test]
async fn pareamento_pela_rede() {
    let (a, b) = (Identity::ephemeral(), Identity::ephemeral());
    let admission = Admission::default();
    let (mut host, address) = receiving(&b, &admission);
    let card = |me: &Identity, name| kkvm_identity::envelope::seal(me, &Card::new(name, None, NOW));

    // Fora do modo de pareamento, uma instalação nova não chega a falar.
    let mut early = Client::connect(&here(), address, &a, Expect::Stranger)
        .await
        .expect("o TLS termina antes de B responder");
    let refused = early.ask(Topic::Pair, card(&a, "Notebook")).await;
    assert_eq!(refused, Err(LanError::NotPaired));
    silence(&mut host).await;

    admission.set_pairing(true);
    let controls = async {
        let mut client = Client::connect(&here(), address, &a, Expect::Stranger)
            .await
            .expect("conecta");
        let mine = card(&a, "Notebook");
        let theirs = client.ask(Topic::Pair, mine.clone()).await.expect("ficha");
        let mut pairing = Pairing::begin(&a, &mine, &theirs, NOW).expect("ficha válida");
        assert_eq!(pairing.peer(), client.peer());
        let decision = pairing.decide_here(&a, true, NOW).unwrap();
        let there = client.ask(Topic::Decide, decision).await.expect("decisão");
        pairing.decided_there(&a, &there, NOW).expect("confere");
        (pairing.number(), pairing.finish(NOW).expect("pareado"))
    };
    let receives = async {
        let request = next(&mut host).await;
        assert_eq!(request.topic, Topic::Pair);
        let mine = card(&b, "Sala");
        let mut pairing = Pairing::begin(&b, &mine, &request.body, NOW).expect("ficha válida");
        assert_eq!(pairing.peer(), request.from);
        request.reply.send(mine);
        let request = next(&mut host).await;
        assert_eq!(request.topic, Topic::Decide);
        pairing
            .decided_there(&b, &request.body, NOW)
            .expect("confere");
        request
            .reply
            .send(pairing.decide_here(&b, true, NOW).unwrap());
        (pairing.number(), pairing.finish(NOW).expect("pareado"))
    };
    let ((number_a, peer_b), (number_b, peer_a)) = tokio::join!(controls, receives);
    assert_eq!(number_a, number_b);
    assert_eq!((peer_a.id, peer_b.id), (a.id(), b.id()));
}

#[tokio::test]
async fn quem_nao_esta_pareado_nao_pede_nada() {
    let (a, b, stranger) = (
        Identity::ephemeral(),
        Identity::ephemeral(),
        Identity::ephemeral(),
    );
    let admission = Admission::only([a.id()]);
    let (mut host, address) = receiving(&b, &admission);
    let mut client = call(address, &stranger, b.id()).await.expect("TLS");
    for topic in [Topic::Invite, Topic::Offer, Topic::Pair, Topic::Cancel] {
        let refused = client.ask(topic, vec![1, 2, 3]).await;
        assert_eq!(refused, Err(LanError::NotPaired), "{topic:?}");
    }
    silence(&mut host).await;

    // Com o pareamento aberto, uma instalação nova só pode parear.
    admission.set_pairing(true);
    let mut client = call(address, &stranger, b.id()).await.expect("TLS");
    let refused = client.ask(Topic::Invite, vec![1]).await;
    assert_eq!(refused, Err(LanError::NotPaired));
    silence(&mut host).await;
}

#[tokio::test]
async fn quem_controla_exige_a_chave_do_par() {
    let (a, b, other) = (
        Identity::ephemeral(),
        Identity::ephemeral(),
        Identity::ephemeral(),
    );
    let (mut host, address) = receiving(&other, &Admission::only([a.id()]));
    let refused = call(address, &a, b.id()).await.err();
    assert_eq!(refused, Some(LanError::WrongPeer));
    silence(&mut host).await;
}

#[tokio::test]
async fn perguntar_quem_e_nao_diz_quem_pergunta() {
    let b = Identity::ephemeral();
    let (mut host, address) = receiving(&b, &Admission::default());
    let found = Client::identify(&here(), address).await;
    assert_eq!(found, Ok(b.id()));
    silence(&mut host).await;
}

#[tokio::test]
async fn endereco_fora_da_rede_nem_e_tentado() {
    let (a, b) = (Identity::ephemeral(), Identity::ephemeral());
    for address in [
        "93.184.216.34:443",
        "192.0.2.1:19446",
        "127.0.0.1:80",
        "0.0.0.0:19446",
        "224.0.0.251:5353",
        "[2606:4700::1111]:19446",
    ] {
        let refused = call(address.parse().unwrap(), &a, b.id()).await.err();
        assert_eq!(refused, Some(LanError::OutsideNetwork), "{address}");
    }
}

#[tokio::test]
async fn esquecer_um_par_vale_na_conexao_aberta() {
    let (a, b) = (Identity::ephemeral(), Identity::ephemeral());
    let admission = Admission::only([a.id()]);
    let (mut host, address) = receiving(&b, &admission);
    let mut client = call(address, &a, b.id()).await.expect("conecta");
    let (answer, ()) = tokio::join!(client.ask(Topic::Invite, vec![1]), async {
        next(&mut host).await.reply.send(vec![2]);
    });
    assert_eq!(answer, Ok(vec![2]));

    admission.set_peers([]);
    assert_eq!(
        client.ask(Topic::Invite, vec![1]).await,
        Err(LanError::NotPaired)
    );
    silence(&mut host).await;
}

#[tokio::test]
async fn sair_da_recepcao_fecha_a_porta() {
    let (a, b) = (Identity::ephemeral(), Identity::ephemeral());
    let admission = Admission::only([a.id()]);
    let (host, address) = receiving(&b, &admission);
    let mut client = call(address, &a, b.id()).await.expect("conecta");
    drop(host);
    noticed().await;
    assert_eq!(
        client.ask(Topic::Invite, vec![1]).await,
        Err(LanError::NotReceiving)
    );
    assert_eq!(
        call(address, &a, b.id()).await.err(),
        Some(LanError::NotReceiving)
    );

    // De volta na mesma porta, o contato religa. Com outra chave, não.
    let mut host = Host::open(&here(), address.port(), &b, admission.clone()).expect("reabre");
    assert_eq!(host.addresses(), [address]);
    let (answer, ()) = tokio::join!(client.ask(Topic::Invite, vec![1]), async {
        next(&mut host).await.reply.send(vec![2]);
    });
    assert_eq!(answer, Ok(vec![2]));
    drop(host);
    noticed().await;
    let _other = Host::open(&here(), address.port(), &Identity::ephemeral(), admission);
    assert_eq!(
        client.ask(Topic::Invite, vec![1]).await,
        Err(LanError::WrongPeer)
    );
}

#[tokio::test]
async fn desistir_avisa_quem_recebe() {
    let (a, b) = (Identity::ephemeral(), Identity::ephemeral());
    let (mut host, address) = receiving(&b, &Admission::only([a.id()]));
    let mut client = call(address, &a, b.id()).await.expect("conecta");
    let mut request = tokio::select! {
        request = next(&mut host) => request,
        _ = client.ask(Topic::Invite, vec![1]) => panic!("ninguém respondeu"),
    };
    drop(client);
    tokio::time::timeout(Duration::from_secs(5), request.reply.abandoned())
        .await
        .expect("percebe a desistência");
}

#[tokio::test]
async fn nao_responder_libera_quem_pediu() {
    let (a, b) = (Identity::ephemeral(), Identity::ephemeral());
    let (mut host, address) = receiving(&b, &Admission::only([a.id()]));
    let mut client = call(address, &a, b.id()).await.expect("conecta");
    let (answer, ()) = tokio::join!(client.ask(Topic::Invite, vec![1]), async {
        drop(next(&mut host).await);
    });
    assert_eq!(answer, Err(LanError::Busy));
}

#[tokio::test]
async fn corpo_grande_nao_chega() {
    let (a, b) = (Identity::ephemeral(), Identity::ephemeral());
    let (mut host, address) = receiving(&b, &Admission::only([a.id()]));
    let mut client = call(address, &a, b.id()).await.expect("conecta");
    let refused = client.ask(Topic::Invite, vec![0; MAX_BODY + 1]).await;
    assert!(
        matches!(refused, Err(LanError::Protocol | LanError::Interrupted)),
        "{refused:?}"
    );
    silence(&mut host).await;
}

#[tokio::test]
async fn porta_ocupada_usa_outra() {
    let b = Identity::ephemeral();
    let (_host, address) = receiving(&b, &Admission::default());
    let second = Host::open(&here(), address.port(), &b, Admission::default()).expect("abre");
    assert_ne!(second.addresses()[0].port(), address.port());
    assert_eq!(second.addresses()[0].ip(), Ipv4Addr::LOCALHOST);
}

/// Sem TLS não há resposta, e conexões mudas não impedem um par de entrar.
#[tokio::test]
async fn conexoes_mudas_nao_tomam_o_lugar() {
    let (a, b) = (Identity::ephemeral(), Identity::ephemeral());
    let (mut host, address) = receiving(&b, &Admission::only([a.id()]));
    let mut plain = TcpStream::connect(address).await.expect("conecta");
    plain
        .write_all(b"POST /v1/invite HTTP/1.1\r\nHost: x\r\nContent-Length: 1\r\n\r\nx")
        .await
        .expect("escreve");
    let mut seen = Vec::new();
    let end = tokio::time::timeout(Duration::from_secs(8), plain.read_to_end(&mut seen)).await;
    assert!(end.is_ok(), "a conexão é encerrada");
    assert!(!seen.starts_with(b"HTTP"), "respondeu sem TLS");

    let mut mute = Vec::new();
    for _ in 0..8 {
        mute.push(TcpStream::connect(address).await.expect("conecta"));
    }
    // Uma tentativa pode esbarrar no próprio prazo enquanto as mudas ocupam os lugares.
    let mut client = loop {
        match call(address, &a, b.id()).await {
            Ok(client) => break client,
            Err(LanError::NoAnswer) => {}
            Err(other) => panic!("{other}"),
        }
    };
    let (answer, ()) = tokio::join!(client.ask(Topic::Invite, vec![1]), async {
        next(&mut host).await.reply.send(vec![2]);
    });
    assert_eq!(answer, Ok(vec![2]));
}
