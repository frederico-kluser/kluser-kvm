//! Regras do sinalizador, com o tempo na mão do teste.

use std::time::Duration;

use kkvm_identity::envelope::seal;
use kkvm_identity::{Identity, Moment, PeerId};
use kkvm_signal::files::{MAX_INSTALLATIONS, MAX_PAIRS, Registry};
use kkvm_signal::hub::{Admission, Hub, MAX_INBOX, MAX_SESSIONS, RelayRules, RelayStep, Usage};
use kkvm_signal::relay::Credential;
use kkvm_signal_api::{
    ACCESS_LIFETIME, ANSWER_LIFETIME, Blob, CHALLENGE_LIFETIME, Incoming, LEASE, Login,
    MAX_ACCEPTS, MAX_BATCH, MAX_ENVELOPE, MAX_SEQUENCE, MESSAGE_LIFETIME, Outgoing, Problem,
    RELAY_LIFETIME, RENEW_EVERY, Refusal, RelayStatus, SESSION_LIMIT, START_LIFETIME, VERSION,
    VISIBILITY, millis,
};
use kkvm_signaling_protocol::{Grants, Inviting, Route};

const ORIGIN: &str = "https://kvm.example.com";
const S: [u8; 16] = [7; 16];
const INSTANT: Duration = Duration::from_millis(1);
const NOBODY: [PeerId; 0] = [];

struct World {
    hub: Hub,
    now: Moment,
    a: Identity,
    b: Identity,
    /// Registrado, mas sem permissão com ninguém.
    c: Identity,
}

fn refusal<T: std::fmt::Debug>(result: Result<T, Problem>) -> Refusal {
    result.expect_err("deveria ter sido recusado").error
}

fn login(me: &Identity, origin: &str, challenge: &[u8]) -> Vec<u8> {
    let challenge = challenge.to_vec();
    let origin = origin.to_owned();
    seal(
        me,
        &Login {
            version: VERSION,
            origin,
            challenge,
        },
    )
}

/// Um envelope qualquer. Para o servidor, o conteúdo é opaco.
fn envelope(me: &Identity, text: &str) -> Vec<u8> {
    login(me, text, &[])
}

impl World {
    fn new() -> Self {
        let [a, b, c] = [1, 2, 3].map(|seed| Identity::from_seed(&[seed; 32]));
        let mut admission = Admission::new(true);
        for id in [a.id(), b.id(), c.id()] {
            admission.admit(id);
        }
        admission.allow(a.id(), b.id());
        let rules = RelayRules {
            configured: true,
            per_month: 5,
            per_day: 3,
        };
        let now = Moment {
            mono: Duration::from_secs(1000),
            unix: 1_767_225_600,
        };
        Self {
            hub: Hub::new(ORIGIN, admission, rules, Usage::default()),
            now,
            a,
            b,
            c,
        }
    }

    fn admission(&self, pairs: &[(PeerId, PeerId)], installations: &[PeerId]) -> Admission {
        let mut admission = Admission::new(true);
        installations.iter().for_each(|id| admission.admit(*id));
        pairs.iter().for_each(|(a, b)| admission.allow(*a, *b));
        admission
    }

    fn pass(&mut self, time: Duration) {
        self.now.mono += time;
        self.now.unix += time.as_secs();
    }

    fn enter(&mut self, seed: u8) -> [u8; 32] {
        let me = Identity::from_seed(&[seed; 32]);
        let challenge = self.hub.challenge(self.now).unwrap();
        self.hub
            .login(&login(&me, ORIGIN, &challenge), self.now)
            .unwrap()
    }

    /// A e B entram, aceitam um ao outro, e B abre a visibilidade.
    fn meet(&mut self) {
        self.enter(1);
        self.enter(2);
        let (a, b) = (self.a.id(), self.b.id());
        self.hub.announce(&a, &[b], false, self.now).unwrap();
        self.hub.announce(&b, &[a], true, self.now).unwrap();
    }

    fn post(
        &mut self,
        seed: u8,
        to: PeerId,
        session: [u8; 16],
        sequence: u32,
    ) -> Result<(), Problem> {
        let me = Identity::from_seed(&[seed; 32]);
        let envelope = Blob(envelope(&me, &format!("mensagem {sequence}")));
        self.hub.post(
            &me.id(),
            Outgoing {
                session,
                to,
                sequence,
                envelope,
            },
            self.now,
        )
    }

    /// A convida e B responde.
    fn negotiate(&mut self) {
        self.meet();
        self.post(1, self.b.id(), S, 1).unwrap();
        self.post(2, self.a.id(), S, 1).unwrap();
    }

    fn read(&mut self, me: PeerId, after: u64) -> Vec<Incoming> {
        let poll = self.hub.begin_poll(&me).unwrap();
        self.hub
            .fetch(&me, poll, after, self.now)
            .unwrap()
            .unwrap_or_default()
    }
}

// Entrada -----------------------------------------------------------------------------------------

#[test]
fn entrar_exige_a_chave_registrada_e_um_desafio_novo() {
    let mut w = World::new();
    let challenge = w.hub.challenge(w.now).unwrap();
    let signed = login(&w.a, ORIGIN, &challenge);
    let access = w.hub.login(&signed, w.now).unwrap();
    assert_eq!(w.hub.caller(&access, w.now).unwrap(), w.a.id());

    // O mesmo desafio não serve de novo, nem para outra instalação.
    assert_eq!(refusal(w.hub.login(&signed, w.now)), Refusal::BadChallenge);
    let other = login(&w.b, ORIGIN, &challenge);
    assert_eq!(refusal(w.hub.login(&other, w.now)), Refusal::BadChallenge);
    // Nem um que o servidor não fez.
    let invented = login(&w.a, ORIGIN, &[9; 32]);
    assert_eq!(
        refusal(w.hub.login(&invented, w.now)),
        Refusal::BadChallenge
    );
    let short = login(&w.a, ORIGIN, &[9; 31]);
    assert_eq!(refusal(w.hub.login(&short, w.now)), Refusal::BadChallenge);
}

#[test]
fn desafio_vence() {
    let mut w = World::new();
    let [first, second] = [(); 2].map(|()| w.hub.challenge(w.now).unwrap());
    w.pass(CHALLENGE_LIFETIME - INSTANT);
    assert!(w.hub.login(&login(&w.a, ORIGIN, &first), w.now).is_ok());
    w.pass(INSTANT);
    let late = w.hub.login(&login(&w.a, ORIGIN, &second), w.now);
    assert_eq!(refusal(late), Refusal::BadChallenge);
}

#[test]
fn entrada_assinada_para_outra_origem_outro_fim_ou_outra_versao_nao_vale() {
    let mut w = World::new();
    // Um servidor mal-intencionado repassa a este o que a pessoa assinou para ele.
    let challenge = w.hub.challenge(w.now).unwrap();
    let elsewhere = login(&w.a, "https://outro.example.net", &challenge);
    assert_eq!(
        refusal(w.hub.login(&elsewhere, w.now)),
        Refusal::WrongOrigin
    );

    let grants = Grants {
        input: true,
        video: false,
    };
    let (_, invite) = Inviting::new(&w.a, w.b.id(), grants, Route::Online, w.now).unwrap();
    assert_eq!(refusal(w.hub.login(&invite, w.now)), Refusal::Malformed);

    let challenge = w.hub.challenge(w.now).unwrap().to_vec();
    let origin = ORIGIN.to_owned();
    let future = seal(
        &w.a,
        &Login {
            version: VERSION + 1,
            origin,
            challenge,
        },
    );
    assert_eq!(refusal(w.hub.login(&future, w.now)), Refusal::Malformed);
    assert_eq!(refusal(w.hub.login(b"lixo", w.now)), Refusal::Malformed);
}

#[test]
fn quem_nao_esta_registrado_so_descobre_isso_provando_a_chave() {
    let mut w = World::new();
    let stranger = Identity::from_seed(&[8; 32]);
    let challenge = w.hub.challenge(w.now).unwrap();
    let mut forged = login(&stranger, ORIGIN, &challenge);
    *forged.last_mut().unwrap() ^= 1;
    assert_eq!(refusal(w.hub.login(&forged, w.now)), Refusal::Malformed);
    let signed = login(&stranger, ORIGIN, &challenge);
    assert_eq!(refusal(w.hub.login(&signed, w.now)), Refusal::NotRegistered);
}

#[test]
fn acesso_vence_e_o_novo_substitui_o_anterior() {
    let mut w = World::new();
    let first = w.enter(1);
    let second = w.enter(1);
    assert_eq!(
        refusal(w.hub.caller(&first, w.now)),
        Refusal::Unauthenticated
    );
    assert!(w.hub.caller(&second, w.now).is_ok());
    assert_eq!(
        refusal(w.hub.caller(&[0; 32], w.now)),
        Refusal::Unauthenticated
    );
    assert_eq!(refusal(w.hub.caller(&[], w.now)), Refusal::Unauthenticated);
    w.pass(ACCESS_LIFETIME - INSTANT);
    assert!(w.hub.caller(&second, w.now).is_ok());
    // Estar visível mantém a presença, e não o acesso.
    w.hub.announce(&w.a.id(), &[], true, w.now).unwrap();
    w.pass(INSTANT);
    assert_eq!(
        refusal(w.hub.caller(&second, w.now)),
        Refusal::Unauthenticated
    );
}

#[test]
fn pedidos_demais_esperam_sem_atrapalhar_os_outros() {
    let mut w = World::new();
    let (a, b) = (w.enter(1), w.enter(2));
    let allowed = (0..1000)
        .take_while(|_| w.hub.caller(&a, w.now).is_ok())
        .count();
    assert!((20..=100).contains(&allowed), "{allowed}");
    let problem = w.hub.caller(&a, w.now).unwrap_err();
    assert_eq!(problem.error, Refusal::TooMany);
    assert!(w.hub.caller(&b, w.now).is_ok());
    // O tempo informado basta.
    w.pass(Duration::from_millis(problem.retry_after_ms.unwrap()));
    assert!(w.hub.caller(&a, w.now).is_ok());
}

#[test]
fn desafios_e_entradas_tem_limite() {
    let mut w = World::new();
    let allowed = (0..10_000)
        .take_while(|_| w.hub.challenge(w.now).is_ok())
        .count();
    assert!((50..=500).contains(&allowed), "{allowed}");

    let mut w = World::new();
    let tried = (0..10_000)
        .take_while(|_| refusal(w.hub.login(b"lixo", w.now)) == Refusal::Malformed)
        .count();
    assert!((50..=500).contains(&tried), "{tried}");

    let mut w = World::new();
    let entered = (0..1000)
        .take_while(|_| {
            w.pass(Duration::from_millis(200));
            let challenge = w.hub.challenge(w.now).unwrap();
            w.hub.login(&login(&w.a, ORIGIN, &challenge), w.now).is_ok()
        })
        .count();
    assert!((5..=20).contains(&entered), "{entered}");
}

// Presença ----------------------------------------------------------------------------------------

#[test]
fn so_se_veem_dois_que_se_aceitam_e_foram_permitidos() {
    let mut w = World::new();
    w.meet();
    let (a, b, c) = (w.a.id(), w.b.id(), w.c.id());
    assert_eq!(w.hub.peers(&a, w.now), [b]);
    // B está visível e A não abriu a visibilidade.
    assert_eq!(w.hub.peers(&b, w.now), NOBODY);

    // C aceita todos e todos o aceitam: falta a permissão de quem administra.
    w.enter(3);
    w.hub.announce(&c, &[a, b], true, w.now).unwrap();
    w.hub.announce(&b, &[a, c], true, w.now).unwrap();
    assert_eq!(w.hub.peers(&c, w.now), NOBODY);
    assert_eq!(w.hub.peers(&b, w.now), NOBODY);

    // Permitido, mas um dos lados não aceita.
    w.hub.announce(&b, &[c], true, w.now).unwrap();
    assert_eq!(w.hub.peers(&a, w.now), NOBODY);
    w.hub.announce(&b, &[a], true, w.now).unwrap();
    w.hub.announce(&a, &[], false, w.now).unwrap();
    assert_eq!(w.hub.peers(&a, w.now), NOBODY);
}

#[test]
fn visibilidade_fecha_sozinha_ou_na_hora() {
    let mut w = World::new();
    w.meet();
    let (a, b) = (w.a.id(), w.b.id());
    w.pass(VISIBILITY - INSTANT);
    assert_eq!(w.hub.peers(&a, w.now), [b]);
    w.pass(INSTANT);
    assert_eq!(w.hub.peers(&a, w.now), NOBODY);

    assert_eq!(w.hub.announce(&b, &[a], true, w.now).unwrap(), VISIBILITY);
    assert_eq!(w.hub.peers(&a, w.now), [b]);
    assert_eq!(
        w.hub.announce(&b, &[a], false, w.now).unwrap(),
        Duration::ZERO
    );
    assert_eq!(w.hub.peers(&a, w.now), NOBODY);
}

#[test]
fn lista_de_aceitos_tem_limite() {
    let mut w = World::new();
    w.enter(1);
    let many = vec![w.b.id(); MAX_ACCEPTS + 1];
    let a = w.a.id();
    assert_eq!(
        refusal(w.hub.announce(&a, &many, true, w.now)),
        Refusal::TooLarge
    );
}

// Mensagens ---------------------------------------------------------------------------------------

#[test]
fn terceiro_recebe_a_mesma_resposta_para_tudo_que_nao_e_dele() {
    let mut w = World::new();
    w.negotiate();
    w.enter(3);
    let (a, b, c) = (w.a.id(), w.b.id(), w.c.id());
    w.hub.announce(&c, &[a, b], true, w.now).unwrap();
    let nobody = [9; 32];
    let same = Problem::from(Refusal::NotAvailable);

    // Convidar alguém visível sem permissão, alguém ausente e alguém que não existe.
    assert_eq!(w.post(3, b, [8; 16], 1), Err(same));
    assert_eq!(w.post(3, a, [8; 16], 1), Err(same));
    assert_eq!(w.post(3, nobody, [8; 16], 1), Err(same));
    assert_eq!(w.post(3, c, [8; 16], 1), Err(same));
    // A sessão de A e B, e uma que não existe.
    for session in [S, [8; 16]] {
        assert_eq!(w.post(3, b, session, 1), Err(same));
        assert_eq!(w.post(3, a, session, 2), Err(same));
        assert_eq!(w.hub.renew(&c, &session, w.now), Err(same));
        assert_eq!(w.hub.relay(&c, &session, w.now), Err(same));
        assert_eq!(w.hub.end(&c, &session, w.now), Err(same));
    }
    assert!(w.read(c, 0).is_empty());
    // As tentativas dele não começaram, encurtaram nem encerraram a sessão dos outros.
    w.pass(START_LIFETIME - INSTANT);
    assert!(w.hub.renew(&a, &S, w.now).is_ok());
}

#[test]
fn convite_exige_destino_visivel_e_a_resposta_nao() {
    let mut w = World::new();
    w.meet();
    let (a, b) = (w.a.id(), w.b.id());
    // A não abriu a visibilidade: B não pode convidá-lo.
    assert_eq!(refusal(w.post(2, a, [8; 16], 1)), Refusal::NotAvailable);
    w.post(1, b, S, 1).unwrap();
    // B fecha a visibilidade, e a conversa em curso continua dos dois lados.
    w.hub.announce(&b, &[a], false, w.now).unwrap();
    w.post(2, a, S, 1).unwrap();
    w.post(1, b, S, 2).unwrap();
    w.post(2, a, S, 2).unwrap();
    assert_eq!(refusal(w.post(1, b, [8; 16], 1)), Refusal::NotAvailable);
    // Dentro da sessão, não dá para falar com outro, mesmo presente.
    w.enter(3);
    let c = w.c.id();
    assert_eq!(refusal(w.post(1, c, S, 3)), Refusal::NotAvailable);
    assert!(w.read(c, 0).is_empty());
}

#[test]
fn quem_assina_precisa_ser_quem_esta_falando() {
    let mut w = World::new();
    w.meet();
    let (a, b) = (w.a.id(), w.b.id());
    let mut send = |bytes: Vec<u8>| {
        let message = Outgoing {
            session: S,
            to: b,
            sequence: 1,
            envelope: Blob(bytes),
        };
        w.hub.post(&a, message, w.now)
    };
    assert_eq!(
        refusal(send(envelope(&w.c, "de outro"))),
        Refusal::Malformed
    );
    assert_eq!(
        refusal(send(b"sem assinatura".to_vec())),
        Refusal::Malformed
    );
    assert_eq!(refusal(send(vec![0; MAX_ENVELOPE + 1])), Refusal::TooLarge);
    assert_eq!(send(envelope(&w.a, "de A")), Ok(()));
}

#[test]
fn repetir_nao_duplica_e_a_ordem_e_exigida() {
    let mut w = World::new();
    w.meet();
    let b = w.b.id();
    // Repetido porque a resposta se perdeu.
    w.post(1, b, S, 1).unwrap();
    w.post(1, b, S, 1).unwrap();
    assert_eq!(w.read(b, 0).len(), 1);
    // Outro conteúdo com o mesmo número, ou um número adiante.
    let message = Outgoing {
        session: S,
        to: b,
        sequence: 1,
        envelope: Blob(envelope(&w.a, "outra coisa")),
    };
    let a = w.a.id();
    assert_eq!(refusal(w.hub.post(&a, message, w.now)), Refusal::OutOfOrder);
    assert_eq!(refusal(w.post(1, b, S, 3)), Refusal::OutOfOrder);
    assert_eq!(refusal(w.post(1, b, [8; 16], 2)), Refusal::NotAvailable);
    w.post(1, b, S, 2).unwrap();
    assert_eq!(refusal(w.post(1, b, S, 1)), Refusal::OutOfOrder);
    for sequence in 3..=MAX_SEQUENCE {
        w.post(1, b, S, sequence).unwrap();
    }
    assert_eq!(
        refusal(w.post(1, b, S, MAX_SEQUENCE + 1)),
        Refusal::OutOfOrder
    );
}

#[test]
fn mensagem_so_sai_da_caixa_depois_de_confirmada() {
    let mut w = World::new();
    w.meet();
    let (a, b) = (w.a.id(), w.b.id());
    (1..=6).for_each(|n| w.post(1, b, S, n).unwrap());
    let first = w.read(b, 0);
    assert_eq!(first.len(), MAX_BATCH);
    assert!(first.iter().all(|m| m.from == a && m.session == S));
    assert_eq!(first[0].envelope, Blob(envelope(&w.a, "mensagem 1")));
    // A resposta se perdeu: a mesma busca devolve o mesmo.
    assert_eq!(w.read(b, 0), first);
    let rest = w.read(b, first[MAX_BATCH - 1].cursor);
    assert_eq!(rest.len(), 6 - MAX_BATCH);
    assert!(rest[0].cursor > first[MAX_BATCH - 1].cursor);
    let last = rest.last().unwrap().cursor;
    assert!(w.read(b, last).is_empty());
    // Confirmado não volta, mesmo que alguém peça desde o começo.
    assert!(w.read(b, 0).is_empty());
    let poll = w.hub.begin_poll(&b).unwrap();
    assert_eq!(
        refusal(w.hub.fetch(&b, poll, last + 1, w.now)),
        Refusal::OutOfOrder
    );
}

#[test]
fn cursor_nunca_volta_mesmo_depois_de_sair_e_entrar() {
    let mut w = World::new();
    w.meet();
    let b = w.b.id();
    w.post(1, b, S, 1).unwrap();
    let before = w.read(b, 0)[0].cursor;
    // Todos saem, e o servidor esquece as duas instalações.
    w.pass(ACCESS_LIFETIME);
    w.hub.expire(w.now);
    assert_eq!(w.hub.totals(), (0, 0, 1));
    w.meet();
    w.post(1, b, S, 1).unwrap();
    let after = w.read(b, before);
    assert_eq!(after.len(), 1);
    // Cabe no maior inteiro exato de um número de JSON lido como ponto flutuante.
    assert!(after[0].cursor > before && after[0].cursor < 1 << 53);
}

#[test]
fn busca_nova_encerra_a_anterior() {
    let mut w = World::new();
    w.meet();
    let b = w.b.id();
    let old = w.hub.begin_poll(&b).unwrap();
    assert_eq!(w.hub.fetch(&b, old, 0, w.now), Ok(None));
    let new = w.hub.begin_poll(&b).unwrap();
    w.post(1, b, S, 1).unwrap();
    assert_eq!(w.hub.fetch(&b, old, 0, w.now), Ok(Some(vec![])));
    assert_eq!(w.hub.fetch(&b, new, 0, w.now).unwrap().unwrap().len(), 1);
}

#[test]
fn mensagem_vence_na_caixa() {
    let mut w = World::new();
    w.negotiate();
    w.pass(MESSAGE_LIFETIME - INSTANT);
    w.enter(2);
    assert_eq!(w.read(w.b.id(), 0).len(), 1);
    w.pass(INSTANT);
    assert!(w.read(w.b.id(), 0).is_empty());
}

#[test]
fn caixa_e_sessoes_tem_limite() {
    let mut w = World::new();
    w.meet();
    let b = w.b.id();
    for n in 0..MAX_SESSIONS {
        w.post(1, b, [n as u8; 16], 1).unwrap();
    }
    assert_eq!(refusal(w.post(1, b, [99; 16], 1)), Refusal::TooMany);
    // Quem foi convidado não perde o direito de convidar.
    let a = w.a.id();
    w.hub.announce(&a, &[b], true, w.now).unwrap();
    w.post(2, a, [100; 16], 1).unwrap();

    // A enche a caixa de B com o que as sessões permitem.
    for sequence in 2..=MAX_SEQUENCE {
        for n in 0..MAX_SESSIONS {
            w.post(1, b, [n as u8; 16], sequence).unwrap();
        }
    }
    assert_eq!(MAX_SESSIONS * MAX_SEQUENCE as usize, MAX_INBOX);
    w.hub.end(&b, &[0; 16], w.now).unwrap();
    let full = w.post(1, b, [101; 16], 1).unwrap_err();
    assert_eq!(full.error, Refusal::TooMany);
    assert!(full.retry_after_ms.is_some());
    // Assim que B confirma alguma coisa, volta a caber.
    let read = w.read(b, 0);
    w.read(b, read[0].cursor);
    w.post(1, b, [101; 16], 1).unwrap();
}

#[test]
fn convites_em_serie_tem_limite() {
    let mut w = World::new();
    w.meet();
    let (a, b) = (w.a.id(), w.b.id());
    let opened = (0..200)
        .take_while(|n| {
            let session = [*n as u8; 16];
            let sent = w.post(1, b, session, 1).is_ok();
            if sent {
                w.hub.end(&a, &session, w.now).unwrap();
                let read = w.read(b, 0);
                w.read(b, read.last().unwrap().cursor);
            }
            sent
        })
        .count();
    assert!((5..=20).contains(&opened), "{opened}");
}

// Sessão ------------------------------------------------------------------------------------------

#[test]
fn convite_sem_resposta_e_resposta_sem_inicio_vencem() {
    let mut w = World::new();
    w.meet();
    let (a, b) = (w.a.id(), w.b.id());
    w.post(1, b, S, 1).unwrap();
    assert_eq!(refusal(w.hub.renew(&a, &S, w.now)), Refusal::NotAvailable);
    w.pass(ANSWER_LIFETIME);
    // A resposta atrasada não encontra mais a sessão.
    assert_eq!(refusal(w.post(2, a, S, 1)), Refusal::NotAvailable);

    let mut w = World::new();
    w.negotiate();
    w.pass(START_LIFETIME - INSTANT);
    assert!(w.hub.renew(&a, &S, w.now).is_ok());
    let mut w = World::new();
    w.negotiate();
    w.pass(START_LIFETIME);
    assert_eq!(refusal(w.hub.renew(&a, &S, w.now)), Refusal::NotAvailable);
}

#[test]
fn sem_renovar_a_sessao_acaba_para_os_dois_e_nao_volta() {
    let mut w = World::new();
    w.negotiate();
    let (a, b) = (w.a.id(), w.b.id());
    let lease = w.hub.renew(&a, &S, w.now).unwrap();
    assert_eq!(lease.valid_for_ms, millis(LEASE));
    assert_eq!(lease.session_ends_in_ms, millis(SESSION_LIMIT));
    w.hub.renew(&b, &S, w.now).unwrap();
    // B continua renovando e A não.
    for _ in 0..2 {
        w.pass(RENEW_EVERY);
        w.hub.renew(&b, &S, w.now).unwrap();
    }
    w.pass(RENEW_EVERY - INSTANT);
    assert!(w.hub.renew(&b, &S, w.now).is_ok());
    w.pass(INSTANT);
    assert_eq!(refusal(w.hub.renew(&b, &S, w.now)), Refusal::NotAvailable);
    assert_eq!(refusal(w.hub.renew(&a, &S, w.now)), Refusal::NotAvailable);
}

#[test]
fn quem_nunca_comeca_a_renovar_tambem_encerra() {
    let mut w = World::new();
    w.negotiate();
    let a = w.a.id();
    w.hub.renew(&a, &S, w.now).unwrap();
    w.pass(LEASE - INSTANT);
    w.hub.renew(&a, &S, w.now).unwrap();
    w.pass(INSTANT);
    assert_eq!(refusal(w.hub.renew(&a, &S, w.now)), Refusal::NotAvailable);
}

#[test]
fn nenhuma_renovacao_passa_de_uma_hora() {
    let mut w = World::new();
    w.negotiate();
    let (a, b) = (w.a.id(), w.b.id());
    let start = w.now.mono;
    let mut last = Duration::ZERO;
    while let Ok(lease) = w.hub.renew(&a, &S, w.now) {
        let until = w.now.mono + Duration::from_millis(lease.valid_for_ms);
        assert!(until <= start + SESSION_LIMIT);
        assert_eq!(
            Duration::from_millis(lease.session_ends_in_ms),
            start + SESSION_LIMIT - w.now.mono
        );
        last = until;
        w.hub.renew(&b, &S, w.now).unwrap();
        w.pass(RENEW_EVERY);
    }
    assert_eq!(last, start + SESSION_LIMIT);
    assert_eq!(w.now.mono, start + SESSION_LIMIT);
}

#[test]
fn encerrar_vale_para_os_dois_e_a_desistencia_ainda_chega() {
    let mut w = World::new();
    w.negotiate();
    let (a, b) = (w.a.id(), w.b.id());
    w.hub.renew(&b, &S, w.now).unwrap();
    w.post(1, b, S, 2).unwrap();
    w.hub.end(&a, &S, w.now).unwrap();
    assert_eq!(refusal(w.hub.renew(&b, &S, w.now)), Refusal::NotAvailable);
    assert_eq!(refusal(w.hub.end(&b, &S, w.now)), Refusal::NotAvailable);
    assert_eq!(w.read(b, 0).len(), 2);
}

#[test]
fn revogar_corta_acesso_presenca_mensagens_e_sessao() {
    let mut w = World::new();
    w.negotiate();
    let (a, b, c) = (w.a.id(), w.b.id(), w.c.id());
    let access = w.enter(1);
    w.hub.renew(&b, &S, w.now).unwrap();
    let without_a = w.admission(&[], &[b, c]);
    assert!(w.hub.set_admission(without_a.clone()));
    assert!(!w.hub.set_admission(without_a));

    assert_eq!(
        refusal(w.hub.caller(&access, w.now)),
        Refusal::Unauthenticated
    );
    assert_eq!(refusal(w.hub.renew(&b, &S, w.now)), Refusal::NotAvailable);
    assert!(w.read(b, 0).is_empty());
    let challenge = w.hub.challenge(w.now).unwrap();
    let again = w.hub.login(&login(&w.a, ORIGIN, &challenge), w.now);
    assert_eq!(refusal(again), Refusal::NotRegistered);
    assert_eq!(w.hub.peers(&b, w.now), NOBODY);
    // Registrado outra vez, começa do zero: nada retoma sozinho.
    let back = w.admission(&[(b, a)], &[a, b, c]);
    w.hub.set_admission(back);
    assert_eq!(
        refusal(w.hub.caller(&access, w.now)),
        Refusal::Unauthenticated
    );
    assert_eq!(refusal(w.hub.renew(&b, &S, w.now)), Refusal::NotAvailable);
}

#[test]
fn separar_ou_deixar_de_aceitar_encerra_so_a_sessao_dos_dois() {
    let (a, b, c) = {
        let w = World::new();
        (w.a.id(), w.b.id(), w.c.id())
    };
    let other = [8; 16];
    let prepare = || {
        let mut w = World::new();
        let both = w.admission(&[(a, b), (c, b)], &[a, b, c]);
        w.hub.set_admission(both);
        w.meet();
        w.enter(3);
        w.hub.announce(&c, &[b], false, w.now).unwrap();
        w.hub.announce(&b, &[a, c], true, w.now).unwrap();
        w.post(1, b, S, 1).unwrap();
        w.post(3, b, other, 1).unwrap();
        w.post(2, a, S, 1).unwrap();
        w.post(2, c, other, 1).unwrap();
        w
    };
    let mut w = prepare();
    let only_c = w.admission(&[(c, b)], &[a, b, c]);
    w.hub.set_admission(only_c);
    assert_eq!(refusal(w.hub.renew(&b, &S, w.now)), Refusal::NotAvailable);
    assert!(w.hub.renew(&b, &other, w.now).is_ok());

    let mut w = prepare();
    w.hub.announce(&b, &[c], false, w.now).unwrap();
    assert_eq!(refusal(w.hub.renew(&a, &S, w.now)), Refusal::NotAvailable);
    assert!(w.hub.renew(&b, &other, w.now).is_ok());
}

// Registro ----------------------------------------------------------------------------------------

#[test]
fn registro_tem_limite() {
    let id = |n: usize| {
        let mut seed = [1; 32];
        seed[..8].copy_from_slice(&(n as u64).to_le_bytes());
        Identity::from_seed(&seed).id()
    };
    let ids: Vec<_> = (0..MAX_INSTALLATIONS).map(id).collect();
    let mut registry = Registry::default();
    for (n, id) in ids.iter().enumerate() {
        registry.register(*id, &format!("Computador {n}")).unwrap();
    }
    assert!(registry.register(id(MAX_INSTALLATIONS), "Outro").is_err());
    registry.register(ids[0], "Nome novo").unwrap();

    let mut pairs = ids
        .iter()
        .enumerate()
        .flat_map(|(n, a)| ids[n + 1..].iter().map(move |b| (*a, *b)));
    for (a, b) in pairs.by_ref().take(MAX_PAIRS) {
        assert!(registry.allow(a, b).unwrap());
    }
    let (a, b) = pairs.next().unwrap();
    assert!(registry.allow(a, b).is_err());
    // Permitir de novo quem já podia não é erro.
    assert!(!registry.allow(ids[1], ids[0]).unwrap());
}

// Relay -------------------------------------------------------------------------------------------

fn credential(name: &str) -> Credential {
    Credential {
        urls: vec!["turn:relay.example.com:3478?transport=udp".into()],
        username: name.into(),
        password: "senha".into(),
    }
}

impl World {
    fn relay(&mut self, me: PeerId) -> RelayStep {
        self.hub.relay(&me, &S, self.now).unwrap()
    }

    /// Os dois lados renovam, e o tempo passa.
    fn keep_for(&mut self, time: Duration) {
        for id in [self.a.id(), self.b.id()] {
            self.hub.renew(&id, &S, self.now).unwrap();
        }
        self.pass(time);
    }

    /// Pede e recebe uma credencial.
    fn issue(&mut self, me: PeerId, name: &str) {
        assert!(matches!(self.relay(me), RelayStep::Issue(_)));
        self.hub
            .relay_issued(&me, &S, Some(credential(name)), self.now);
    }

    fn username(&mut self, me: PeerId) -> String {
        match self.relay(me) {
            RelayStep::Answer(RelayStatus::Ready, Some(relay)) => relay.username,
            other => panic!("sem credencial: {other:?}"),
        }
    }
}

#[test]
fn credencial_so_para_sessao_respondida_e_uma_por_participante() {
    let mut w = World::new();
    w.meet();
    let (a, b) = (w.a.id(), w.b.id());
    w.post(1, b, S, 1).unwrap();
    // B ainda não respondeu: ninguém recebe.
    assert_eq!(refusal(w.hub.relay(&a, &S, w.now)), Refusal::NotAvailable);
    assert_eq!(refusal(w.hub.relay(&b, &S, w.now)), Refusal::NotAvailable);
    w.post(2, a, S, 1).unwrap();
    assert!(matches!(w.relay(a), RelayStep::Issue(_)));
    // Um segundo pedido igual espera o primeiro, sem gastar outra.
    assert_eq!(w.relay(a), RelayStep::Wait);
    w.hub.relay_issued(&a, &S, Some(credential("de A")), w.now);
    w.issue(b, "de B");
    assert_eq!(w.username(a), "de A");
    assert_eq!(w.username(b), "de B");
    assert_eq!(w.hub.relay_usage(w.now), (2, 5));
}

#[test]
fn credencial_valida_nao_prolonga_a_sessao() {
    let mut w = World::new();
    w.negotiate();
    let a = w.a.id();
    w.issue(a, "de A");
    assert!(RELAY_LIFETIME > SESSION_LIMIT);
    w.hub.renew(&a, &S, w.now).unwrap();
    w.pass(LEASE);
    assert_eq!(refusal(w.hub.relay(&a, &S, w.now)), Refusal::NotAvailable);
    assert_eq!(refusal(w.hub.renew(&a, &S, w.now)), Refusal::NotAvailable);
    // E deixa de valer no provedor. Cada uma é devolvida uma vez.
    assert_eq!(w.hub.take_revocations(), ["de A"]);
    assert_eq!(w.hub.take_revocations(), [""; 0]);
}

#[test]
fn falha_do_provedor_nao_e_erro_e_pode_ser_tentada_depois() {
    let mut w = World::new();
    w.negotiate();
    let a = w.a.id();
    assert!(matches!(w.relay(a), RelayStep::Issue(_)));
    w.hub.relay_issued(&a, &S, None, w.now);
    assert_eq!(
        w.relay(a),
        RelayStep::Answer(RelayStatus::Unavailable, None)
    );
    // A sessão segue, com a rota direta.
    assert!(w.hub.renew(&a, &S, w.now).is_ok());
    w.pass(Duration::from_secs(10));
    w.issue(a, "segunda tentativa");
    assert_eq!(w.username(a), "segunda tentativa");
}

#[test]
fn cota_do_dia_do_mes_e_chave_de_desligar() {
    let mut w = World::new();
    w.negotiate();
    let (a, b) = (w.a.id(), w.b.id());
    // Três por dia para cada um: a quarta falha seguida já não chega ao provedor.
    for _ in 0..3 {
        assert!(matches!(w.relay(a), RelayStep::Issue(_)));
        w.hub.relay_issued(&a, &S, None, w.now);
        w.keep_for(Duration::from_secs(10));
    }
    assert_eq!(w.relay(a), RelayStep::Answer(RelayStatus::OverQuota, None));
    // B tem a cota dele, até o teto de cinco no mês somando todos.
    assert_eq!(w.hub.relay_usage(w.now), (3, 5));
    for _ in 0..2 {
        assert!(matches!(w.relay(b), RelayStep::Issue(_)));
        w.hub.relay_issued(&b, &S, None, w.now);
        w.keep_for(Duration::from_secs(10));
    }
    assert_eq!(w.relay(b), RelayStep::Answer(RelayStatus::OverQuota, None));
    // Outro dia e outro mês, outra conta. 1º de fevereiro de 2026.
    w.now.unix = 1_769_904_000;
    assert_eq!(w.hub.relay_usage(w.now), (0, 5));
    assert_eq!(
        w.relay(a),
        RelayStep::Issue(Usage {
            month: 202602,
            issued: 1
        })
    );
    w.hub.relay_issued(&a, &S, Some(credential("de A")), w.now);

    // Desligar impede as novas e não derruba a que já existe.
    let mut off = w.admission(&[(a, b)], &[a, b]);
    off.relay = false;
    w.hub.set_admission(off);
    assert_eq!(w.relay(b), RelayStep::Answer(RelayStatus::Disabled, None));
    assert_eq!(w.username(a), "de A");
}

#[test]
fn uso_do_mes_sobrevive_a_reinicio_e_sem_provedor_nao_ha_relay() {
    let mut w = World::new();
    let used = Usage {
        month: 202601,
        issued: 5,
    };
    let rules = RelayRules {
        configured: true,
        per_month: 5,
        per_day: 3,
    };
    let admission = w.admission(&[(w.a.id(), w.b.id())], &[w.a.id(), w.b.id()]);
    w.hub = Hub::new(ORIGIN, admission.clone(), rules, used);
    w.negotiate();
    assert_eq!(
        w.relay(w.a.id()),
        RelayStep::Answer(RelayStatus::OverQuota, None)
    );

    let none = RelayRules {
        configured: false,
        ..rules
    };
    w.hub = Hub::new(ORIGIN, admission, none, Usage::default());
    w.negotiate();
    assert_eq!(
        w.relay(w.a.id()),
        RelayStep::Answer(RelayStatus::NotConfigured, None)
    );
}

#[test]
fn credencial_que_chega_tarde_e_revogada() {
    let mut w = World::new();
    w.negotiate();
    let (a, b) = (w.a.id(), w.b.id());
    assert!(matches!(w.relay(a), RelayStep::Issue(_)));
    w.hub.end(&b, &S, w.now).unwrap();
    w.hub.relay_issued(&a, &S, Some(credential("tarde")), w.now);
    assert_eq!(w.hub.take_revocations(), ["tarde"]);
}
