//! A conexão pela internet, com as duas pontas e o relay neste computador.
//!
//! O que depende de NAT, firewall e de outro servidor TURN está no laboratório `tests/e2e/wan-sim`.

mod estacao;

use std::time::{Duration, Instant};

use estacao::{Authority, Station, access};
use kkvm_media::{Coded, Format};
use kkvm_net::{
    Interface, Proposal, Reach, RelayAccess, RelayTransport, RouteKind, Servers, Trouble, Wire,
    WireError,
};
use kkvm_transport::{Down, LinkEvent, Pace};
use kkvm_wire::Lane;
use tokio::net::UdpSocket;
use tokio::time::{sleep, timeout};

const SECOND: Duration = Duration::from_secs(1);

/// Só o relay.
fn through(relay: RelayAccess) -> Servers {
    Servers {
        stun: Vec::new(),
        relay: Some(relay),
    }
}

/// Um lado: o que o sinalizador deu a ele e o que a pessoa escolheu.
type Side<'a> = (&'a Servers, Reach);

async fn offer((servers, reach): Side<'_>) -> Result<(Proposal, String), WireError> {
    Wire::offer_online(&[Interface::loopback()], servers, reach, true).await
}

async fn answer((servers, reach): Side<'_>, offer: &str) -> Result<(Wire, String), WireError> {
    Wire::answer_online(&[Interface::loopback()], servers, reach, true, offer).await
}

/// Liga as duas pontas e espera a conexão abrir.
async fn connect(a: Side<'_>, b: Side<'_>) -> (Wire, Wire) {
    let (proposal, description) = offer(a).await.expect("proposta");
    let (mut b, description) = answer(b, &description).await.expect("resposta");
    let mut a = proposal.accept(&description).expect("aceita");
    let up = async { tokio::join!(a.next(), b.next()) };
    let up = timeout(10 * SECOND, up).await;
    assert_eq!(up, Ok((LinkEvent::Up, LinkEvent::Up)));
    (a, b)
}

/// Anda até esta ponta terminar.
async fn end(wire: &mut Wire) -> Down {
    loop {
        if let LinkEvent::Down(why) = wire.next().await {
            return why;
        }
    }
}

/// Anda com as duas pontas por este tempo, ou até uma delas terminar.
async fn run(a: &mut Wire, b: &mut Wire, time: Duration) -> Option<Down> {
    let end = Instant::now() + time;
    loop {
        let event = tokio::select! {
            event = a.next() => event,
            event = b.next() => event,
            () = tokio::time::sleep_until(end.into()) => return None,
        };
        if let LinkEvent::Down(why) = event {
            return Some(why);
        }
    }
}

/// Manda números pelas três vias, nos dois sentidos, e confere o que chegou.
async fn exchange(a: &mut Wire, b: &mut Wire) {
    const COUNT: u32 = 60;
    let mut got = [[0u32; 3]; 2];
    let mut clock = tokio::time::interval(Duration::from_millis(5));
    let (mut n, start) = (0, Instant::now());
    while got.iter().any(|side| side[0] < COUNT) || (n < COUNT) {
        assert!(start.elapsed() < 10 * SECOND, "chegou só {got:?}");
        let (side, event) = tokio::select! {
            _ = clock.tick(), if n < COUNT => {
                for lane in Lane::ALL {
                    a.send(lane, &n.to_le_bytes()).expect("envia");
                    b.send(lane, &n.to_le_bytes()).expect("envia");
                }
                n += 1;
                continue;
            }
            event = a.next() => (0, event),
            event = b.next() => (1, event),
        };
        let LinkEvent::Packet(lane, bytes) = event else {
            panic!("{event:?}");
        };
        let count = &mut got[side][lane as usize];
        if lane == Lane::Input {
            // Nada falta e nada sai de ordem.
            assert_eq!(bytes, count.to_le_bytes());
        }
        *count += 1;
    }
    // As vias com perda perdem pouco em um computador só.
    let lossy = got.iter().flat_map(|side| &side[1..]);
    assert!(lossy.clone().all(|n| *n > COUNT * 3 / 4), "{got:?}");
}

/// Espera a estação não ter mais nenhuma reserva.
async fn vacant(station: &Station) {
    let start = Instant::now();
    while station.reservations().0 > 0 {
        assert!(start.elapsed() < 5 * SECOND, "a reserva ficou para trás");
        sleep(Duration::from_millis(10)).await;
    }
}

/// Uma conexão só pelo relay, do começo ao fim.
async fn only_relay(station: &Station, authorities: Vec<Vec<u8>>, via: RelayTransport) {
    let servers = through(RelayAccess {
        authorities,
        ..access([station.url()])
    });
    let side = (&servers, Reach::RelayOnly);
    let (mut a, mut b) = connect(side, side).await;
    exchange(&mut a, &mut b).await;
    for wire in [&a, &b] {
        assert_eq!(wire.route_kind(), Some(RouteKind::Relay(via)));
        assert_eq!(wire.troubles().relay, None);
    }
    assert_eq!(station.reservations(), (2, 2));

    // A despedida passa pelo relay antes de a reserva ser devolvida.
    a.close();
    assert_eq!(end(&mut a).await, Down::Local);
    assert_eq!(timeout(SECOND, end(&mut b)).await, Ok(Down::Remote));
    vacant(station).await;
    // O que se soube continua valendo.
    assert_eq!(a.route_kind(), Some(RouteKind::Relay(via)));
    assert_eq!(a.troubles().relay, None);
}

#[tokio::test]
async fn as_tres_vias_passam_por_um_relay_udp() {
    only_relay(&Station::udp().await, Vec::new(), RelayTransport::Udp).await;
}

#[tokio::test]
async fn as_tres_vias_passam_por_um_relay_tcp() {
    only_relay(&Station::tcp().await, Vec::new(), RelayTransport::Tcp).await;
}

#[tokio::test]
async fn as_tres_vias_passam_por_um_relay_tls() {
    let authority = Authority::new();
    let station = Station::tls(authority.serve("localhost")).await;
    only_relay(&station, vec![authority.der()], RelayTransport::Tls).await;
}

/// No modo só relay a descrição tem um candidato, que é o reservado. Este computador não aparece nela.
#[tokio::test]
async fn a_descricao_do_modo_so_relay_tem_um_candidato() {
    let station = Station::udp().await;
    let mut servers = through(access([station.url()]));
    servers.stun = vec![format!("stun:{}", station.at)];
    let (_proposal, description) = offer((&servers, Reach::RelayOnly)).await.expect("proposta");
    let candidates: Vec<_> = description
        .lines()
        .filter(|l| l.starts_with("a=candidate:"))
        .collect();
    assert_eq!(candidates.len(), 1);
    assert!(candidates[0].contains(" typ relay raddr 0.0.0.0 rport 0"));

    let (_proposal, description) = offer((&servers, Reach::Any)).await.expect("proposta");
    let count = |kind| description.matches(kind).count();
    // Visto de fora, o endereço é o mesmo: não há NAT aqui, e ele não é repetido.
    assert_eq!(
        [" typ host", " typ srflx", " typ relay"].map(count),
        [1, 0, 1]
    );
}

/// O caminho direto vence quando os dois lados deixam. Basta um não deixar para não haver nenhum.
#[tokio::test]
async fn o_modo_so_relay_de_um_lado_vale_para_os_dois() {
    let station = Station::udp().await;
    let servers = through(access([station.url()]));
    let (any, only) = ((&servers, Reach::Any), (&servers, Reach::RelayOnly));

    let (mut a, mut b) = connect(any, any).await;
    exchange(&mut a, &mut b).await;
    assert_eq!(a.route_kind(), Some(RouteKind::Direct));
    assert_eq!(b.route_kind(), Some(RouteKind::Direct));
    // A reserva fica à espera enquanto a sessão existe, e some com ela.
    assert_eq!(station.reservations(), (2, 2));
    drop((a, b));
    vacant(&station).await;

    let relayed = Some(RouteKind::Relay(RelayTransport::Udp));
    for (one, other) in [(any, only), (only, any)] {
        let (mut a, mut b) = connect(one, other).await;
        exchange(&mut a, &mut b).await;
        assert_eq!(a.route_kind(), relayed);
        assert_eq!(b.route_kind(), relayed);
        drop((a, b));
        vacant(&station).await;
    }
}

/// UDP é o preferido, e cada um dos outros só entra quando os melhores não respondem. Há uma reserva por
/// lado, mesmo com vários endereços.
#[tokio::test]
async fn o_melhor_transporte_que_responde_e_usado() {
    let authority = Authority::new();
    let udp = Station::udp().await;
    let tcp = Station::tcp().await;
    let tls = Station::tls(authority.serve("localhost")).await;
    let all = [&udp, &tcp, &tls];
    let servers = through(RelayAccess {
        authorities: vec![authority.der()],
        // A ordem dos endereços não importa.
        ..access([tls.url(), tcp.url(), udp.url(), udp.url()])
    });
    let side = (&servers, Reach::RelayOnly);
    let mut before = 0;
    for (station, via) in [
        (&udp, RelayTransport::Udp),
        (&tcp, RelayTransport::Tcp),
        (&tls, RelayTransport::Tls),
    ] {
        let (a, b) = connect(side, side).await;
        assert_eq!(a.route_kind(), Some(RouteKind::Relay(via)));
        assert_eq!(b.route_kind(), Some(RouteKind::Relay(via)));
        before += 2;
        let total: usize = all.iter().map(|s| s.reservations().1).sum();
        assert_eq!(total, before, "{via:?}");
        drop((a, b));
        vacant(station).await;
        // O próximo só funciona sem este.
        station.freeze();
    }
}

/// Sem relay, a conexão direta segue funcionando, e o motivo fica guardado. No modo só relay, ele é o erro.
async fn without_relay(relay: RelayAccess, trouble: Trouble) {
    let servers = through(relay);
    let start = Instant::now();
    let refused = offer((&servers, Reach::RelayOnly)).await.err();
    assert!(
        matches!(refused, Some(WireError::Relay(e)) if e == trouble),
        "{refused:?} em vez de {trouble:?}"
    );
    assert!(start.elapsed() < 4 * SECOND, "{:?}", start.elapsed());

    let side = (&servers, Reach::Any);
    let (mut a, mut b) = connect(side, side).await;
    exchange(&mut a, &mut b).await;
    for wire in [&a, &b] {
        assert_eq!(wire.route_kind(), Some(RouteKind::Direct));
        assert_eq!(wire.troubles().relay, Some(trouble));
    }
}

#[tokio::test]
async fn credencial_recusada() {
    for station in [Station::udp().await, Station::tcp().await] {
        let relay = RelayAccess {
            credential: "outra".into(),
            ..access([station.url()])
        };
        without_relay(relay, Trouble::Credential).await;
        assert_eq!(station.reservations(), (0, 0));
    }
}

#[tokio::test]
async fn relay_sem_lugar() {
    for station in [Station::udp().await, Station::tcp().await] {
        station.fill();
        without_relay(access([station.url()]), Trouble::Quota).await;
    }
}

#[tokio::test]
async fn relay_que_nao_responde() {
    // Um engole os pacotes, o outro aceita a conexão e se cala, e no terceiro não há ninguém.
    let (udp, tcp) = (Station::udp().await, Station::tcp().await);
    udp.freeze();
    tcp.freeze();
    let closed = UdpSocket::bind("127.0.0.1:0").await.expect("soquete");
    let empty = closed.local_addr().expect("endereço");
    drop(closed);
    let urls = [
        udp.url(),
        tcp.url(),
        format!("turn:{empty}"),
        format!("turn:{empty}?transport=tcp"),
    ];
    without_relay(access(urls), Trouble::Silent).await;
}

#[tokio::test]
async fn relay_que_nao_existe() {
    // Este domínio é reservado: nenhum servidor de nomes o conhece.
    let url = "turn:relay.invalid:3478".to_owned();
    without_relay(access([url]), Trouble::Name).await;
}

#[tokio::test]
async fn relay_de_um_tipo_desconhecido() {
    let url = "turn:127.0.0.1:3478?transport=sctp".to_owned();
    without_relay(access([url]), Trouble::Unusable).await;
}

#[tokio::test]
async fn servidor_que_nao_e_um_relay() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await;
    let listener = listener.expect("soquete");
    let at = listener.local_addr().expect("endereço");
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            use tokio::io::AsyncWriteExt;
            let _ = stream.write_all(b"\xffnada disso").await;
        }
    });
    let url = format!("turn:{at}?transport=tcp");
    without_relay(access([url]), Trouble::Refused).await;
}

#[tokio::test]
async fn certificado_de_outro_nome_ou_de_quem_ninguem_conhece() {
    let authority = Authority::new();
    let other = Station::tls(authority.serve("outro.example.com")).await;
    let relay = RelayAccess {
        authorities: vec![authority.der()],
        ..access([other.url()])
    };
    without_relay(relay, Trouble::Certificate).await;
    // O nome certo não basta: quem o assinou precisa ser de confiança.
    let unknown = Station::tls(authority.serve("localhost")).await;
    without_relay(access([unknown.url()]), Trouble::Certificate).await;
    let relay = RelayAccess {
        authorities: vec![Authority::new().der()],
        ..access([unknown.url()])
    };
    without_relay(relay, Trouble::Certificate).await;
    assert_eq!(other.reservations().1 + unknown.reservations().1, 0);
}

/// Um motivo que vale para qualquer caminho encerra a procura, e o mais explicativo é o que fica.
#[tokio::test]
async fn o_motivo_que_mais_explica_e_o_que_fica() {
    let silent = Station::udp().await;
    silent.freeze();
    let authority = Authority::new();
    let other = Station::tls(authority.serve("outro.example.com")).await;
    let relay = RelayAccess {
        authorities: vec![authority.der()],
        ..access([silent.url(), other.url()])
    };
    without_relay(relay, Trouble::Certificate).await;
}

#[tokio::test]
async fn sem_nenhum_servidor_so_ha_o_caminho_direto() {
    let none = Servers::default();
    let (mut a, mut b) = connect((&none, Reach::Any), (&none, Reach::Any)).await;
    exchange(&mut a, &mut b).await;
    assert_eq!(a.route_kind(), Some(RouteKind::Direct));
    assert_eq!(a.troubles().relay, Some(Trouble::Absent));
    assert_eq!(a.troubles().stun, Some(Trouble::Absent));
    let refused = offer((&none, Reach::RelayOnly)).await.err();
    assert!(matches!(refused, Some(WireError::Relay(Trouble::Absent))));

    // Sem placa nenhuma, nem isso.
    let refused = Wire::offer_online(&[], &none, Reach::Any, false).await;
    assert!(matches!(refused.err(), Some(WireError::NoCard)));
}

/// Quem só aceita relay recusa um par que não tem um, antes de mandar qualquer coisa a ele.
#[tokio::test]
async fn o_modo_so_relay_recusa_um_par_sem_relay() {
    let station = Station::udp().await;
    let (none, servers) = (Servers::default(), through(access([station.url()])));

    let (_proposal, description) = offer((&none, Reach::Any)).await.expect("proposta");
    let refused = answer((&servers, Reach::RelayOnly), &description).await;
    assert!(matches!(refused.err(), Some(WireError::PeerWithoutRelay)));

    let (proposal, description) = offer((&servers, Reach::RelayOnly)).await.expect("proposta");
    let (_b, description) = answer((&none, Reach::Any), &description)
        .await
        .expect("resposta");
    let refused = proposal.accept(&description);
    assert!(matches!(refused.err(), Some(WireError::PeerWithoutRelay)));
    vacant(&station).await;
}

/// O relay que sai do ar encerra a conexão, que não volta sozinha.
async fn dies(station: Station, stop: fn(&Station), limit: Duration) {
    let servers = through(access([station.url()]));
    let side = (&servers, Reach::RelayOnly);
    let (mut a, mut b) = connect(side, side).await;
    exchange(&mut a, &mut b).await;
    // As últimas confirmações. Nenhuma tecla fica à espera de resposta.
    assert_eq!(run(&mut a, &mut b, SECOND / 2).await, None);
    stop(&station);
    let ends = async { tokio::join!(end(&mut a), end(&mut b)) };
    let ends = timeout(limit, ends).await;
    assert_eq!(ends, Ok((Down::PathLost, Down::PathLost)));
    for wire in [&mut a, &mut b] {
        assert_eq!(wire.troubles().relay, Some(Trouble::Lost));
        assert!(timeout(SECOND / 5, wire.next()).await.is_err());
    }
}

#[tokio::test]
async fn relay_tcp_que_cai_encerra_na_hora() {
    // Sem o aviso da conexão, o silêncio só seria notado em mais de três segundos.
    dies(Station::tcp().await, Station::kill, 2 * SECOND).await;
}

#[tokio::test]
async fn relay_udp_que_cai_e_notado() {
    dies(Station::udp().await, Station::kill, 4 * SECOND).await;
}

#[tokio::test]
async fn relay_que_se_cala_e_notado() {
    dies(Station::udp().await, Station::freeze, 4 * SECOND).await;
}

/// Se a primeira tecla já sai no instante do corte, a parada continua
/// obrigatória mesmo quando ainda falta uma consulta para saber a causa.
#[tokio::test]
async fn uma_tecla_no_instante_do_corte_nao_espera_o_diagnostico() {
    let station = Station::udp().await;
    let servers = through(access([station.url()]));
    let side = (&servers, Reach::RelayOnly);
    let (mut a, mut b) = connect(side, side).await;
    exchange(&mut a, &mut b).await;
    station.freeze();
    a.send(Lane::Input, b"tecla").expect("envio");
    assert_eq!(timeout(2 * SECOND, end(&mut a)).await, Ok(Down::Stalled));
}

/// Com teclas à espera de confirmação, a conexão acaba antes disso. A culpa ainda é do relay.
#[tokio::test]
async fn relay_que_se_cala_enquanto_alguem_digita() {
    let station = Station::udp().await;
    let servers = through(access([station.url()]));
    let side = (&servers, Reach::RelayOnly);
    let (mut a, mut b) = connect(side, side).await;
    exchange(&mut a, &mut b).await;
    // Confirme a rajada inicial antes de simular a falha. O diagnóstico
    // exige 200 ms sem resposta a uma consulta. Sem observar a consulta,
    // uma pausa do executor pode consumir essa margem antes dos 500 ms
    // da primeira tecla. O prazo abaixo inclui a espera por essa prova.
    assert_eq!(run(&mut a, &mut b, SECOND / 2).await, None);
    station.freeze();
    let start = Instant::now();
    tokio::select! {
        () = station.unanswered() => {}
        why = end(&mut a) => panic!("fim antes da consulta: {why:?}"),
        () = sleep(SECOND) => panic!("faltou a consulta ao relay"),
    }
    let mut clock = tokio::time::interval(Duration::from_millis(20));
    let why = loop {
        tokio::select! {
            _ = clock.tick() => {
                // Quando a conexão acabar, o acontecimento conta por quê.
                let _ = a.send(Lane::Input, b"tecla");
            }
            why = end(&mut a) => break why,
        }
    };
    assert_eq!(why, Down::Stalled);
    assert!(start.elapsed() < 2 * SECOND, "{:?}", start.elapsed());
    assert_eq!(a.troubles().relay, Some(Trouble::Lost));
}

/// Se a conexão é direta, o relay pode cair à vontade.
#[tokio::test]
async fn perder_o_relay_nao_derruba_o_caminho_direto() {
    let station = Station::tcp().await;
    let servers = through(access([station.url()]));
    let side = (&servers, Reach::Any);
    let (mut a, mut b) = connect(side, side).await;
    exchange(&mut a, &mut b).await;
    assert_eq!(a.route_kind(), Some(RouteKind::Direct));
    station.kill();
    assert_eq!(run(&mut a, &mut b, SECOND).await, None);
    assert_eq!(a.troubles().relay, Some(Trouble::Lost));
    exchange(&mut a, &mut b).await;
}

/// A sessão que usa o relay não passa do prazo da credencial.
#[tokio::test]
async fn a_credencial_do_relay_tem_prazo() {
    let station = Station::udp().await;
    let mut servers = through(RelayAccess {
        valid_for: 3 * SECOND,
        ..access([station.url()])
    });
    let start = Instant::now();
    let side = (&servers, Reach::RelayOnly);
    let (mut a, mut b) = connect(side, side).await;
    assert_eq!(timeout(5 * SECOND, end(&mut a)).await, Ok(Down::PathLost));
    assert_eq!(a.troubles().relay, Some(Trouble::Expired));
    let time = start.elapsed();
    assert!((2 * SECOND..4 * SECOND).contains(&time), "{time:?}");
    assert_eq!(timeout(SECOND, end(&mut b)).await, Ok(Down::PathLost));
    vacant(&station).await;

    // Quem está em um caminho direto só devolve a reserva.
    servers.relay.as_mut().expect("há relay").valid_for = SECOND;
    let side = (&servers, Reach::Any);
    let (mut a, mut b) = connect(side, side).await;
    assert_eq!(run(&mut a, &mut b, 2 * SECOND).await, None);
    assert_eq!(a.troubles().relay, Some(Trouble::Expired));
    vacant(&station).await;
    exchange(&mut a, &mut b).await;
}

/// Quem desiste no meio não deixa reserva para trás, em qualquer ponto.
#[tokio::test]
async fn desistir_devolve_a_reserva() {
    for station in [Station::udp().await, Station::tcp().await] {
        let servers = through(access([station.url()]));
        let side = (&servers, Reach::RelayOnly);
        for ms in [0, 1, 2, 5, 10, 20, 50, 100, 200] {
            let _ = timeout(Duration::from_millis(ms), offer(side)).await;
        }
        // Uma proposta sem resposta, e uma conexão que não chegou a abrir.
        let (proposal, description) = offer(side).await.expect("proposta");
        let (b, _) = answer(side, &description).await.expect("resposta");
        drop((proposal, b));
        // Dá tempo de uma reserva atrasada chegar.
        sleep(SECOND / 2).await;
        vacant(&station).await;
        assert!(station.reservations().1 >= 2);
    }
}

/// O endereço que o servidor mostra vai para o par, junto com o da placa.
#[tokio::test]
async fn o_endereco_visto_de_fora_vai_na_descricao() {
    use turn_server_proto::types::stun::attribute::XorMappedAddress;
    use turn_server_proto::types::stun::message::{Message, MessageWriteVec};
    use turn_server_proto::types::stun::prelude::{MessageWrite, MessageWriteExt};

    let seen = "198.51.100.7:40000";
    let mut stun = Vec::new();
    // O segundo diz o mesmo, e o terceiro não responde.
    for answers in [true, true, false] {
        let socket = UdpSocket::bind("127.0.0.1:0").await.expect("soquete");
        stun.push(format!("stun:{}", socket.local_addr().expect("endereço")));
        tokio::spawn(async move {
            let mut buffer = [0; 1024];
            while let Ok((size, from)) = socket.recv_from(&mut buffer).await {
                let request = Message::from_bytes(&buffer[..size]).expect("pedido");
                let id = request.transaction_id();
                let mut reply = Message::builder_success(&request, MessageWriteVec::new());
                let mapped = XorMappedAddress::new(seen.parse().expect("endereço"), id);
                reply.add_attribute(&mapped).expect("cabe");
                if answers {
                    let _ = socket.send_to(&reply.finish(), from).await;
                }
            }
        });
    }
    let mut servers = Servers { stun, relay: None };
    let start = Instant::now();
    let (_proposal, description) = offer((&servers, Reach::Any)).await.expect("proposta");
    assert!(start.elapsed() < SECOND, "{:?}", start.elapsed());
    assert_eq!(description.matches(" typ srflx").count(), 1);
    assert!(description.contains(" 198.51.100.7 40000 typ srflx raddr 0.0.0.0 rport 0"));

    // Sem resposta, a descrição sai do mesmo jeito, com o que há.
    servers.stun.drain(..2);
    let (_proposal, description) = offer((&servers, Reach::Any)).await.expect("proposta");
    assert_eq!(description.matches("a=candidate:").count(), 1);
    assert!(start.elapsed() < 4 * SECOND);
}

/// Pelo relay a imagem não passa do teto dele, e as teclas não esperam por ela.
#[tokio::test]
async fn a_imagem_respeita_o_teto_do_relay() {
    const LIMIT: u32 = 5_000_000;
    let station = Station::udp().await;
    let servers = through(RelayAccess {
        max_bits_per_second: LIMIT,
        ..access([station.url()])
    });
    let side = (&servers, Reach::RelayOnly);
    let (mut a, mut b) = connect(side, side).await;
    let pace = Pace {
        first: 12_000_000,
        most: 20_000_000,
    };
    a.watch(1, Format::Vp8).expect("assiste");
    b.share(1, Format::Vp8, pace).expect("mostra");

    // Doze megabits por segundo, se coubessem.
    let mut clock = tokio::time::interval(Duration::from_micros(16_667));
    let (mut room, mut shown) = (true, 0u32);
    let (mut frames, mut bits, mut keys, mut budget) = (0, 0, 0, 0);
    let start = Instant::now();
    while start.elapsed() < 4 * SECOND {
        tokio::select! {
            _ = clock.tick() => {
                a.send(Lane::Input, b"tecla").expect("envia");
                if room {
                    let mut bytes = vec![7; 25_000];
                    bytes[0] = u8::from(shown > 0);
                    room = b.show(&Coded {
                        key: shown == 0,
                        at: Instant::now(),
                        bytes: bytes.into(),
                    });
                    shown += 1;
                }
            }
            event = b.next() => match event {
                LinkEvent::Room => room = true,
                LinkEvent::Packet(Lane::Input, _) => keys += 1,
                LinkEvent::Measure(measure) => budget = budget.max(measure.budget),
                LinkEvent::Refresh => {}
                other => panic!("{other:?}"),
            },
            event = a.next() => match event {
                LinkEvent::Image { frame, .. } => {
                    frames += 1;
                    bits += frame.bytes.len() as u64 * 8;
                }
                other => panic!("{other:?}"),
            },
        }
    }
    assert!(budget > 0 && budget <= LIMIT / 5 * 4, "avisou {budget}");
    assert!(bits / 4 < LIMIT.into(), "{bits} bits em quatro segundos");
    assert!(frames > 20, "{frames} quadros");
    assert!(keys > 150, "{keys} teclas");
}
