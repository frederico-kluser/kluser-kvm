//! Dois computadores se encontram pelo sinalizador de verdade, com falhas, desistências e reinícios no
//! caminho.

mod comum;

use std::pin::pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::http::Method;
use comum::{Mode, World, answered, clock, failed, hurry, ids, jump, receive, silent};
use kkvm_identity::{Identity, Moment, PeerId};
use kkvm_online::{Installation, KnownPeer, OnlineError, RENEW_EVERY, RelayStatus, Server};
use kkvm_signal::files::Registry;
use kkvm_signal::relay::Mode as Provider;
use kkvm_signal_api::{ACCESS_LIFETIME, LEASE, SESSION_LIMIT, VISIBILITY, route};
use kkvm_signaling_protocol::{
    Grants, Invited, Inviting, Reply, Route, Sdp, Seen, SessionId, cancel, is_cancel,
};
use tokio::time::timeout;

const S: SessionId = SessionId([7; 16]);
const INPUT: Grants = Grants {
    input: true,
    video: false,
};

fn now() -> Moment {
    let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    Moment {
        mono: Duration::from_secs(1),
        unix: unix.unwrap().as_secs(),
    }
}

/// Um envelope qualquer, assinado por `me`. O número só o torna diferente dos outros.
fn letter(me: &Identity, to: &Identity, number: u8) -> Vec<u8> {
    cancel(me, to.id(), SessionId([number; 16]))
}

impl World {
    /// A escreve e B responde: a sessão existe para os dois.
    async fn talk(&self) -> (Installation, Installation, KnownPeer, KnownPeer) {
        let (a, b, to_b) = self.meet().await;
        a.send(to_b, S, letter(&self.a, &self.b, 1)).await.unwrap();
        let to_a = receive(&b).await.from;
        b.send(to_a, S, letter(&self.b, &self.a, 1)).await.unwrap();
        assert_eq!(receive(&a).await.from.id(), self.b.id());
        (a, b, to_b, to_a)
    }
}

/// Do convite ao acordo, com relay, validade e desistência, sem nada simulado além da borda e do
/// provedor de relay.
#[tokio::test]
async fn negociacao_completa_entre_dois_computadores() {
    let w = World::start().await;
    let (a, b, to_b) = w.meet().await;
    let (key_a, key_b) = (&*w.a, &*w.b);

    let (inviting, invite) = Inviting::new(key_a, to_b.id(), INPUT, Route::Online, now()).unwrap();
    let session = inviting.session();
    a.send(to_b, session, invite).await.unwrap();

    let request = receive(&b).await;
    assert_eq!((request.from.id(), request.session), (w.a.id(), session));
    let trusted = |id: &PeerId| *id == w.a.id();
    let mut seen = Seen::default();
    let invited = Invited::open(key_b, &request.envelope, trusted, &mut seen, now()).unwrap();
    let (awaiting, grant) = invited.grant(key_b, INPUT, now()).unwrap();
    b.send(request.from, session, grant).await.unwrap();

    let answer = receive(&a).await.envelope;
    let Reply::Granted(granted) = inviting.reply(key_a, &answer, now()).unwrap() else {
        panic!("B autorizou");
    };
    // Cada um recebe a própria credencial.
    let (relay_a, relay_b) = (
        a.relay(session).await.unwrap(),
        b.relay(session).await.unwrap(),
    );
    assert_eq!(relay_a.relay_status, RelayStatus::Ready);
    let (relay_a, relay_b) = (relay_a.relay.unwrap(), relay_b.relay.unwrap());
    assert_ne!(relay_a.username, relay_b.username);

    let (offering, offer) = granted.offer(key_a, 1, Sdp("proposta".into())).unwrap();
    a.send(to_b, session, offer).await.unwrap();
    let offer = receive(&b).await.envelope;
    let offered = awaiting.offer(key_b, &offer, now()).unwrap();
    let (at_b, answer) = offered.answer(key_b, Sdp("resposta".into())).unwrap();
    b.send(request.from, session, answer).await.unwrap();
    let answer = receive(&a).await.envelope;
    let at_a = offering.answer(key_a, &answer, now()).unwrap();
    assert_eq!((at_a.session, at_b.session), (session, session));
    assert_eq!(at_a.remote, Sdp("resposta".into()));

    // Os dois começam a renovar, e a validade serve à máquina de sessão.
    let origin = Instant::now();
    let (lease_a, lease_b) = (
        a.renew(session).await.unwrap(),
        b.renew(session).await.unwrap(),
    );
    for lease in [lease_a.since(origin), lease_b.since(origin)] {
        assert!(lease.until <= LEASE + Duration::from_secs(5));
        assert!(lease.until > LEASE - Duration::from_secs(5));
        assert!(lease.hard_limit > SESSION_LIMIT - Duration::from_secs(5));
    }

    // A desiste. O aviso assinado chega, e a sessão acaba para os dois.
    let bye = cancel(key_a, w.b.id(), session);
    a.send(to_b, session, bye).await.unwrap();
    a.end(session).await.unwrap();
    let bye = receive(&b).await.envelope;
    assert!(is_cancel(key_b, &w.a.id(), session, &bye));
    jump(RENEW_EVERY).await;
    assert_eq!(failed(b.renew(session).await), OnlineError::NotAvailable);
}

/// Quem controla refaz as esperas a cada tecla. Nenhuma mensagem se perde, se repete ou troca de lugar.
#[tokio::test]
async fn cancelar_sem_parar_nao_perde_nem_repete() {
    let w = World::start().await;
    let (a, b, to_b, _) = w.talk().await;
    let sent: Vec<_> = (2..=6).map(|n| letter(&w.a, &w.b, n)).collect();
    let mut got = Vec::new();
    let mut waiting = sent.iter();
    let mut current = waiting.next();
    while got.len() < sent.len() {
        // A cada volta, as duas esperas são abandonadas logo depois de começar.
        tokio::task::yield_now().await;
        if let Some(letter) = current
            && let Ok(result) = timeout(Duration::ZERO, a.send(to_b, S, letter.clone())).await
        {
            result.unwrap();
            current = waiting.next();
        }
        if let Ok(message) = timeout(Duration::ZERO, b.next()).await {
            got.push(message.unwrap().envelope);
        }
    }
    assert_eq!(got, sent);
    // Repetir a última depois de confirmada não a entrega de novo.
    a.send(to_b, S, sent[4].clone()).await.unwrap();
    assert!(silent(&b).await);
}

/// O pedido termina mesmo que quem o espera desista mil vezes por segundo.
#[tokio::test]
async fn renovar_em_um_laco_que_nunca_para() {
    let w = World::start().await;
    let (a, _b, ..) = w.talk().await;
    let hurried = async || {
        loop {
            if let Ok(lease) = timeout(Duration::ZERO, a.renew(S)).await {
                return lease.unwrap();
            }
            tokio::task::yield_now().await;
        }
    };
    let first = hurried().await;
    assert_eq!(w.gate().count(route::LEASE), 1);
    // A próxima só sai na hora certa.
    assert!(
        timeout(Duration::from_millis(300), a.renew(S))
            .await
            .is_err()
    );
    assert_eq!(w.gate().count(route::LEASE), 1);
    jump(RENEW_EVERY).await;
    let second = hurried().await;
    assert_eq!(w.gate().count(route::LEASE), 2);
    assert!(second.until >= first.until + RENEW_EVERY - Duration::from_secs(1));
}

/// Sem resposta, a renovação insiste enquanto a validade dura, e não além dela.
#[tokio::test]
async fn renovacao_desiste_quando_a_validade_vence() {
    let w = World::start().await;
    let (a, _b, ..) = w.talk().await;
    let first = a.renew(S).await.unwrap();
    w.gate().mode = Mode::Broken(502);
    assert!(failed(hurry(a.renew(S)).await).is_temporary());
    assert!(w.gate().count(route::LEASE) > 3);
    // A maior pausa entre duas tentativas é de 5 s, e uma que passaria do prazo não é feita.
    let margin = Duration::from_secs(2);
    assert!(clock() < first.until + margin);
    assert!(clock() > first.until - Duration::from_secs(5) - margin);
}

/// Um servidor que promete mais do que o contrato não alonga nada, e o que ele inventa sobre estranhos não
/// chega a quem usa.
#[tokio::test]
async fn servidor_nao_pode_mais_do_que_o_contrato() {
    let w = World::start().await;
    let (a, _b, ..) = w.talk().await;
    let first = a.renew(S).await.unwrap();
    jump(RENEW_EVERY).await;
    w.gate().mode =
        Mode::Forged(r#"{"valid_for_ms":99999999,"session_ends_in_ms":99999999}"#.into());
    let asked = clock();
    let lease = a.renew(S).await.unwrap();
    assert!(lease.until <= clock() + LEASE && lease.until >= asked + LEASE);
    assert!(first.hard_limit <= clock() + SESSION_LIMIT);
    assert_eq!(lease.hard_limit, first.hard_limit);
    jump(RENEW_EVERY).await;
    w.gate().mode = Mode::Forged(r#"{"valid_for_ms":45000,"session_ends_in_ms":10000}"#.into());
    let lease = a.renew(S).await.unwrap();
    assert_eq!(lease.until, lease.hard_limit);
    w.gate().mode = Mode::Forged(r#"{"visible_for_ms":99999999}"#.into());
    let until = a.announce(&[w.b.id()], true).await.unwrap().unwrap();
    assert!(until <= clock() + VISIBILITY);

    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let message = |cursor: u64, from: &Identity, envelope: &str| {
        let (session, from) = (hex(&S.0), hex(&from.id()));
        format!(
            r#"{{"cursor":{cursor},"session":"{session}","from":"{from}","envelope":"{envelope}"}}"#
        )
    };
    let far = 1 << 52;
    let forged = [
        message(far, &w.c, "AQ"),
        message(far + 1, &w.b, "Ag"),
        message(far + 1, &w.b, "Aw"),
    ];
    w.gate().mode = Mode::Forged(format!(r#"{{"messages":[{}]}}"#, forged.join(",")));
    let first = a.next().await.unwrap();
    assert_eq!((first.from.id(), first.envelope), (w.b.id(), vec![2]));
    // Responder sempre a mesma coisa, sem esperar, também não vira um laço apertado.
    let before = w.gate().count(route::MESSAGES);
    assert!(silent(&a).await);
    assert!(w.gate().count(route::MESSAGES) <= before + 4);

    let peers = [hex(&w.c.id()), hex(&w.b.id())];
    w.gate().mode = Mode::Forged(format!(r#"{{"peers":["{}"]}}"#, peers.join("\",\"")));
    assert_eq!(ids(&a.peers().await.unwrap()), [w.b.id()]);
    // Nem uma resposta sem fim é guardada.
    let endless = vec![hex(&w.b.id()); 4000].join("\",\"");
    w.gate().mode = Mode::Forged(format!(r#"{{"peers":["{endless}"]}}"#));
    assert_eq!(failed(a.peers().await), OnlineError::Protocol);
}

/// O que ainda não tinha saído quando a sessão foi encerrada não sai mais, mesmo que alguém ainda espere.
#[tokio::test]
async fn encerrar_vence_o_que_estava_na_fila() {
    let w = World::start().await;
    let (a, b, to_b, _) = w.talk().await;
    w.gate().mode = Mode::Broken(502);
    let late = letter(&w.a, &w.b, 2);
    let mut sending = pin!(a.send(to_b, S, late.clone()));
    let waited = timeout(Duration::from_millis(400), sending.as_mut()).await;
    assert!(waited.is_err());
    let ending = a.end(S);
    while w.gate().count(route::END) == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    w.gate().mode = Mode::Gated;
    assert_eq!(failed(sending.await), OnlineError::NotAvailable);
    ending.await.unwrap();
    // Depois do pedido de encerrar, nenhuma mensagem saiu daqui.
    let log = w.gate().log.clone();
    let end = log.iter().position(|(_, path)| path == route::END).unwrap();
    let message = (Method::POST, route::MESSAGES.to_owned());
    assert!(!log[end..].contains(&message));
    assert!(silent(&b).await);
    assert_eq!(failed(b.renew(S).await), OnlineError::NotAvailable);
    // O mesmo identificador não ressuscita: seria preciso que B estivesse visível para um convite novo.
    b.announce(&[w.a.id()], false).await.unwrap();
    assert_eq!(
        failed(a.send(to_b, S, late).await),
        OnlineError::NotAvailable
    );
}

#[tokio::test]
async fn encerrar_nao_depende_de_quem_espera() {
    let w = World::start().await;
    let (a, b, ..) = w.talk().await;
    drop(a.end(S));
    drop(a);
    answered(&w, route::END).await;
    assert_eq!(failed(b.renew(S).await), OnlineError::NotAvailable);
}

#[tokio::test]
async fn queda_curta_do_servidor_nao_perde_mensagem() {
    let w = World::start().await;
    let (a, b, to_b, _) = w.talk().await;
    let waiting = timeout(Duration::from_millis(50), b.next()).await;
    assert!(waiting.is_err());
    // A resposta se perde depois de o servidor já ter aceitado a mensagem. A repetição não a duplica.
    w.gate().lose = Some((Method::POST, route::MESSAGES, Mode::Gated));
    let sent = [2, 3].map(|n| letter(&w.a, &w.b, n));
    a.send(to_b, S, sent[0].clone()).await.unwrap();
    w.gate().mode = Mode::Broken(530);
    let ((), (), received) = tokio::join!(
        async {
            tokio::time::sleep(Duration::from_millis(600)).await;
            w.gate().mode = Mode::Gated;
        },
        async { a.send(to_b, S, sent[1].clone()).await.unwrap() },
        async { [b.next().await.unwrap(), b.next().await.unwrap()].map(|m| m.envelope) },
    );
    assert_eq!(received, sent);
    assert!(silent(&b).await);
}

/// O servidor aceitou a mensagem, e quem a enviou não soube nem depois de insistir. Ela vai de novo antes da
/// próxima, com o mesmo número, e chega uma vez só.
#[tokio::test]
async fn mensagem_sem_confirmacao_vai_antes_da_proxima() {
    let w = World::start().await;
    let (a, b, to_b, _) = w.talk().await;
    let sent = [2, 3].map(|n| letter(&w.a, &w.b, n));
    w.gate().lose = Some((Method::POST, route::MESSAGES, Mode::Broken(502)));
    assert!(failed(hurry(a.send(to_b, S, sent[0].clone())).await).is_temporary());
    w.gate().mode = Mode::Gated;
    a.send(to_b, S, sent[1].clone()).await.unwrap();
    let received = [receive(&b).await.envelope, receive(&b).await.envelope];
    assert_eq!(received, sent);
    assert!(silent(&b).await);
}

/// Um convite recusado não fica na fila. Quando o par aparece, só chega o que foi enviado depois.
#[tokio::test]
async fn convite_recusado_nao_sai_mais_tarde() {
    let w = World::start().await;
    let (a, b, to_b) = w.meet().await;
    b.announce(&[w.a.id()], false).await.unwrap();
    let invites = [1, 2].map(|n| letter(&w.a, &w.b, n));
    let refused = a.send(to_b, S, invites[0].clone()).await;
    assert_eq!(failed(refused), OnlineError::NotAvailable);
    b.announce(&[w.a.id()], true).await.unwrap();
    a.send(to_b, S, invites[1].clone()).await.unwrap();
    assert_eq!(receive(&b).await.envelope, invites[1]);
    assert!(silent(&b).await);
}

#[tokio::test]
async fn reinicio_do_servidor_exige_entrar_de_novo() {
    let w = World::start().await;
    let (a, b, ..) = w.talk().await;
    w.restart().await;
    assert_eq!(failed(a.renew(S).await), OnlineError::AccessEnded);
    assert_eq!(failed(b.next().await), OnlineError::AccessEnded);
    assert_eq!(failed(b.peers().await), OnlineError::AccessEnded);
    drop((a, b));

    // De volta, nada retomou: nem presença, nem quem cada um aceita, nem a sessão.
    let (a, b) = (w.join(&w.a).await, w.join(&w.b).await);
    a.announce(&[w.b.id()], false).await.unwrap();
    assert!(a.peers().await.unwrap().is_empty());
    assert_eq!(failed(a.renew(S).await), OnlineError::NotAvailable);
    b.announce(&[w.a.id()], true).await.unwrap();
    assert_eq!(ids(&a.peers().await.unwrap()), [w.b.id()]);
}

/// O servidor reinicia logo antes da troca de acesso. A troca dá certo, mas a presença se foi, e isso não
/// pode passar em silêncio.
#[tokio::test]
async fn reinicio_percebido_na_troca_de_acesso() {
    let w = World::start().await;
    let a = w.join(&w.a).await;
    a.announce(&[w.b.id()], false).await.unwrap();
    jump(ACCESS_LIFETIME * 4 / 5).await;
    w.restart().await;
    assert_eq!(failed(a.peers().await), OnlineError::AccessEnded);
}

/// O acesso é trocado antes de vencer, sem que a presença ou a sessão percebam, mesmo que a resposta da
/// troca se perca.
#[tokio::test]
async fn acesso_e_renovado_em_uso() {
    let w = World::start().await;
    let (a, b, to_b, _) = w.talk().await;
    let (mut lease_a, mut lease_b) = (a.renew(S).await.unwrap(), b.renew(S).await.unwrap());
    let logins = w.gate().count(route::LOGIN);
    w.gate().lose = Some((Method::POST, route::LOGIN, Mode::Gated));
    let mut spent = Duration::ZERO;
    while spent < ACCESS_LIFETIME * 3 / 2 {
        jump(RENEW_EVERY).await;
        spent += RENEW_EVERY;
        let (next_a, next_b) = (a.renew(S).await.unwrap(), b.renew(S).await.unwrap());
        assert!(next_a.until > lease_a.until && next_b.until > lease_b.until);
        (lease_a, lease_b) = (next_a, next_b);
    }
    // Uma troca de cada lado, mais a que se perdeu.
    assert_eq!(w.gate().count(route::LOGIN), logins + 3);
    a.send(to_b, S, letter(&w.a, &w.b, 2)).await.unwrap();
    assert_eq!(receive(&b).await.session, S);
}

/// Um pedido que saiu com o acesso antigo e chegou depois da troca é refeito com o novo.
#[tokio::test]
async fn pedido_em_voo_sobrevive_a_troca_de_acesso() {
    let w = World::start().await;
    let a = w.join(&w.a).await;
    let second = Duration::from_secs(1);
    jump(ACCESS_LIFETIME * 4 / 5 - 5 * second).await;
    w.gate().hold = Some((Method::GET, route::PEERS));
    while w.gate().hold.is_some() {
        assert!(timeout(second / 100, a.peers()).await.is_err());
    }
    jump(6 * second).await;
    a.announce(&[w.b.id()], false).await.unwrap();
    assert_eq!(w.gate().count(route::LOGIN), 2);
    assert!(a.peers().await.unwrap().is_empty());
    assert_eq!(w.gate().count(route::PEERS), 2);
}

#[tokio::test]
async fn sem_uso_o_acesso_vence() {
    let w = World::start().await;
    let a = w.join(&w.a).await;
    a.announce(&[w.b.id()], false).await.unwrap();
    jump(ACCESS_LIFETIME).await;
    let logins = w.gate().count(route::LOGIN);
    assert_eq!(failed(a.peers().await), OnlineError::AccessEnded);
    assert_eq!(w.gate().count(route::LOGIN), logins);
}

#[tokio::test]
async fn revogado_ou_substituido_perde_o_acesso() {
    let w = World::start().await;
    let (a, b, ..) = w.talk().await;
    // Outro programa entra com a mesma identidade: vale o último.
    let other = w.join(&w.a).await;
    assert_eq!(failed(a.peers().await), OnlineError::AccessEnded);
    assert!(other.renew(S).await.is_ok());

    let remove = |registry: &mut Registry| {
        registry.remove(&w.a.id());
        Ok(())
    };
    w.folder.edit(remove).unwrap();
    // O sinalizador relê o registro em menos de um segundo.
    let revoked = loop {
        match other.peers().await {
            Ok(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            Err(error) => break error,
        }
    };
    assert_eq!(revoked, OnlineError::AccessEnded);
    assert_eq!(failed(b.renew(S).await), OnlineError::NotAvailable);
    drop(other);
    let again = w.open(&w.server()).await.authenticate(w.a.clone()).await;
    assert_eq!(failed(again), OnlineError::NotRegistered);
}

/// Tirar alguém da lista vale na hora, até para o que ele já tinha escrito e com o servidor fora do ar.
#[tokio::test]
async fn quem_deixa_de_ser_aceito_nao_e_mais_ouvido() {
    let w = World::start().await;
    let (a, b, _, to_a) = w.talk().await;
    assert!(timeout(Duration::ZERO, a.next()).await.is_err());
    b.send(to_a, S, letter(&w.b, &w.a, 2)).await.unwrap();
    // Espera a mensagem chegar aqui, sem lê-la.
    tokio::time::sleep(Duration::from_millis(300)).await;
    w.gate().mode = Mode::Broken(502);
    let telling = timeout(Duration::from_millis(50), a.announce(&[], false)).await;
    assert!(telling.is_err());
    assert!(silent(&a).await);
    w.gate().mode = Mode::Gated;
    a.announce(&[], false).await.unwrap();
    assert_eq!(failed(b.renew(S).await), OnlineError::NotAvailable);
}

/// Quem não é permitido não encontra ninguém e não é encontrado, mesmo que todos se aceitem.
#[tokio::test]
async fn terceiro_nao_ve_nem_e_visto() {
    let w = World::start().await;
    let (a, b, _) = w.meet().await;
    let c = w.join(&w.c).await;
    let everyone = [w.a.id(), w.b.id(), w.c.id()];
    for here in [&a, &b, &c] {
        here.announce(&everyone, true).await.unwrap();
    }
    assert!(c.peers().await.unwrap().is_empty());
    assert_eq!(ids(&a.peers().await.unwrap()), [w.b.id()]);
    assert_eq!(ids(&b.peers().await.unwrap()), [w.a.id()]);
}

#[tokio::test]
async fn visibilidade_fecha_sozinha_e_na_ordem_pedida() {
    let w = World::start().await;
    let (a, b, _) = w.meet().await;
    let before = Instant::now();
    let until = b.announce(&[w.a.id()], true).await.unwrap().unwrap();
    assert!(until >= before + VISIBILITY - Duration::from_secs(1));
    assert!(until <= Instant::now() + VISIBILITY);
    jump(VISIBILITY).await;
    assert!(a.peers().await.unwrap().is_empty());

    // Abre, desiste de esperar e fecha. O pedido de abrir não pode chegar por último.
    let accepts = [w.a.id()];
    let open = timeout(Duration::ZERO, b.announce(&accepts, true)).await;
    assert!(open.is_err());
    assert_eq!(b.announce(&accepts, false).await.unwrap(), None);
    assert!(a.peers().await.unwrap().is_empty());
}

#[tokio::test]
async fn falta_de_relay_nao_e_erro() {
    let w = World::start().await;
    let (a, b, ..) = w.talk().await;
    w.relay.set(Provider::Down);
    let servers = a.relay(S).await.unwrap();
    assert_eq!(
        (servers.relay, servers.relay_status),
        (None, RelayStatus::Unavailable)
    );
    assert_eq!(servers.stun, ["stun:stun.example.com:3478"]);
    w.relay.set(Provider::Works);
    assert_eq!(b.relay(S).await.unwrap().relay_status, RelayStatus::Ready);
    // Uma sessão que não existe é.
    assert_eq!(
        failed(a.relay(SessionId([8; 16])).await),
        OnlineError::NotAvailable
    );
}

/// Soltar a instalação para tudo o que ela fazia.
#[tokio::test]
async fn soltar_para_de_perguntar() {
    let w = World::start().await;
    let a = w.join(&w.a).await;
    assert!(silent(&a).await);
    assert_eq!(w.gate().count(route::MESSAGES), 1);
    drop(a);
    jump(Duration::from_secs(60)).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(w.gate().count(route::MESSAGES), 1);
}

/// O motor roda em uma thread só e não precisa de nada que seja `Send`; quem quiser mover a instalação
/// entre threads também pode.
#[tokio::test]
async fn serve_a_um_motor_de_uma_thread_e_a_varias() {
    fn movable<T: Send + Sync>(_: &T) {}
    let w = World::start().await;
    let a = w.join(&w.a).await;
    movable(&a);
    fn sendable<T: Send>(_: T) {}
    sendable(a.next());
    sendable(a.renew(S));
    let server: Server = w.server();
    movable(&server);
    sendable(server.enter("123456"));
    let not_send = std::rc::Rc::new(());
    let shared = Arc::new(a);
    let local = tokio::task::LocalSet::new();
    let here = shared.clone();
    local
        .run_until(async move {
            let done = tokio::task::spawn_local(async move {
                let _held = not_send;
                here.peers().await
            });
            assert!(done.await.unwrap().unwrap().is_empty());
        })
        .await;
}
