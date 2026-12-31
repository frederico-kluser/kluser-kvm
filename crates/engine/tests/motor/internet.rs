//! Duas mesas simuladas, servidor HTTP, chaves e conexão WebRTC do produto. Só loopback.
#[path = "../../../online/tests/comum/mod.rs"]
mod edge;
#[path = "recuperacao.rs"]
mod recuperacao;
#[path = "../../../net/tests/estacao/mod.rs"]
mod turn;

use std::sync::Arc;
use std::time::{Duration, Instant};

use kkvm_engine::{
    AccessStage, Command, Failure, ImageStage, Reach, RouteKind, ServerProfile, Stage,
};
use kkvm_platform::{Held, Phase};
use kkvm_session::Cause;
use kkvm_signal::counters::Count;
use kkvm_signal::files::Folder;
use kkvm_signal::relay::{Credential, Pending, RelayFailure, RelayProvider};
use kkvm_signal::service::{RelaySetup, Service, Settings};
use kkvm_signal::{Listener, serve};
use kkvm_signaling_protocol::RefusalReason;
use tokio::task::JoinHandle;

use crate::bancada::{A, BOTH, EXIT, INPUT, SHIFT, Side, begin, paired, press, release, until};

struct Lab {
    a: Side,
    b: Side,
    profile: ServerProfile,
    service: Arc<Service>,
    server: JoinHandle<()>,
    dir: tempfile::TempDir,
}

impl Drop for Lab {
    fn drop(&mut self) {
        self.server.abort();
    }
}

impl Lab {
    async fn new() -> Self {
        Self::with_relay(None).await
    }

    async fn with_relay(relay: Option<RelaySetup>) -> Self {
        let [a, b] = paired();
        let dir = tempfile::tempdir().unwrap();
        let folder = Folder::open(dir.path()).unwrap();
        folder
            .edit(|registry| {
                registry.register(a.id, "Mesa")?;
                registry.register(b.id, "Sala")?;
                registry.set_relay(relay.is_some());
                registry.allow(a.id, b.id)
            })
            .unwrap();
        let listener = Listener::bind(0).await.unwrap();
        let profile = ServerProfile::loopback(listener.port().unwrap(), None).unwrap();
        let service = Service::new(Settings {
            origin: profile.origin().to_owned(),
            folder,
            stun: Vec::new(),
            relay,
        })
        .unwrap();
        let server = tokio::spawn(serve(listener, service.clone(), std::future::pending()));
        Self {
            a,
            b,
            profile,
            service,
            server,
            dir,
        }
    }

    fn enter(&self, side: &Side) {
        assert!(side.view().online.is_none());
        side.ask(Command::GoOnline(self.profile.clone()));
        let view = side.wait("entrada", |v| {
            v.online
                .as_ref()
                .is_some_and(|o| o.stage == AccessStage::Ready)
        });
        assert!(view.online.as_ref().unwrap().visible_until.is_none());
        assert!(!view.searching && view.receiving.is_none());
    }

    fn invite(&self, reach: Reach, video: bool) {
        let (a, b) = (&self.a, &self.b);
        self.enter(b);
        self.enter(a);
        assert!(a.view().online.as_ref().unwrap().peers.is_empty());
        b.ask(Command::VisibleOnline(true));
        b.wait("visibilidade", |v| {
            v.online.as_ref().unwrap().visible_until.is_some()
        });
        a.ask(Command::RefreshOnline);
        a.wait("par visível", |v| {
            v.online.as_ref().unwrap().peers == [b.id]
        });
        if video {
            a.wait("formatos", |v| v.can_watch);
            b.wait("formatos", |v| v.can_show);
        }
        a.ask(Command::ConnectOnline {
            peer: b.id,
            reach,
            video,
        });
        let view = b.wait_stage(Stage::Invited);
        let session = view.session.as_ref().unwrap();
        assert_eq!(session.reach, Some(reach));
        assert_eq!(session.route, None);
        assert_eq!(session.grants.video, video);
        assert!(!b.projector.is_asking());
        assert_eq!(self.service.counters.get(Count::Renewed), 0);
    }

    fn connect(&self, video: bool) {
        self.invite(Reach::Any, video);
        self.b
            .ask(Command::Decide(Some(if video { BOTH } else { INPUT })));
        for side in [&self.a, &self.b] {
            let view = side.wait_stage(Stage::Ready);
            assert_eq!(
                view.session.as_ref().unwrap().route,
                Some(RouteKind::Direct)
            );
            assert!(view.online.as_ref().unwrap().visible_until.is_none());
        }
        assert_eq!(self.service.counters.get(Count::Renewed), 2);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn imagem_entrada_e_saida_local() {
    let lab = Lab::new().await;
    let (a, b) = (&lab.a, &lab.b);
    lab.connect(true);
    until("seletor", || b.projector.is_asking());
    b.show(0);
    a.wait_image(ImageStage::Live);
    begin(a, b);
    a.desk.tap(A);
    b.wait_seen(&[press(A), release(A)]);
    a.desk.tap(EXIT);
    a.wait_end();
    b.wait_end();
    for side in [a, b] {
        assert!(side.view().online.is_none());
        assert!(side.desk.pressed().is_empty());
    }
    assert_eq!(lab.service.counters.get(Count::Posted), 4);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn separar_par_com_imagem_ativa_solta_o_modificador_e_nao_retoma() {
    let lab = Lab::new().await;
    let (a, b) = (&lab.a, &lab.b);
    lab.connect(true);
    until("seletor", || b.projector.is_asking());
    b.show(0);
    a.wait_image(ImageStage::Live);
    begin(a, b);
    a.desk.hold(Held::Key(SHIFT), Phase::Down);
    b.wait_seen(&[press(SHIFT)]);

    let folder = Folder::open(lab.dir.path()).unwrap();
    assert!(
        folder
            .edit(|registry| Ok(registry.separate(a.id, b.id)))
            .unwrap()
    );
    let start = Instant::now();
    lab.service.tick();
    let ends = [a.wait_end(), b.wait_end()];
    // Basta a primeira renovação negada. Esperar vencer a autorização antiga levaria 45 s.
    assert!(start.elapsed() < Duration::from_secs(20));
    assert!(ends.iter().all(|e| e.started));
    assert!(
        ends.iter().any(|e| e.cause == Cause::LeaseExpired),
        "{ends:?}"
    );
    assert_eq!(lab.service.counters.get(Count::Renewed), 2);
    let cleanup = Instant::now();
    b.wait_seen(&[release(SHIFT)]);
    a.desk.hold(Held::Key(SHIFT), Phase::Up);
    // O prazo vale para a soltura e o fechamento nas duas pontas. Confira
    // tudo antes de voltar a gravar o cadastro no disco e reautorizar o par.
    for side in [a, b] {
        until("fechamento dos auxiliares", || {
            !side.desk.is_watched() && side.projector.in_use() == [0; 3]
        });
        assert!(side.desk.pressed().is_empty());
        assert!(!side.projector.is_asking());
        assert!(side.view().online.is_none());
    }
    assert!(cleanup.elapsed() < Duration::from_millis(750));

    // Restabelecer a autorização não pode reativar a sessão encerrada.
    folder.edit(|registry| registry.allow(a.id, b.id)).unwrap();
    lab.service.tick();
    for side in [a, b] {
        side.ask(Command::Decide(Some(BOTH)));
        side.ask(Command::Dismiss);
        side.wait("fim da autorização", |v| {
            v.outcome.is_none() && v.session.is_none() && v.online.is_none()
        });
        assert!(!side.desk.is_watched());
        assert_eq!(side.projector.in_use(), [0; 3]);
        assert!(side.desk.pressed().is_empty());
        assert!(!side.projector.is_asking());
        side.desk.seen();
        side.desk.tap(A);
        side.wait_seen(&[press(A), release(A)]);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recusa_assinada_sem_concessao() {
    let lab = Lab::new().await;
    lab.invite(Reach::Any, true);
    lab.b.ask(Command::Decide(None));
    assert_eq!(
        lab.a.wait_end().failure,
        Some(Failure::Refused(RefusalReason::Declined))
    );
    assert!(!lab.b.wait_end().started);
    assert!(!lab.b.projector.is_asking());
    assert_eq!(lab.service.counters.get(Count::Renewed), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sair_cancela_o_convite_e_invalida_a_resposta() {
    let lab = Lab::new().await;
    lab.invite(Reach::Any, false);
    lab.a.ask(Command::GoOffline);
    assert_eq!(lab.b.wait_end().cause, Cause::PeerStop);
    lab.b.ask(Command::Decide(Some(INPUT)));
    lab.b.ask(Command::Dismiss);
    lab.b.wait("aviso fechado", |v| v.outcome.is_none());
    assert!(lab.b.view().session.is_none());
    assert_eq!(lab.service.counters.get(Count::Renewed), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn so_relay_jamais_tenta_a_rota_direta_quando_falta_relay() {
    let lab = Lab::new().await;
    lab.invite(Reach::RelayOnly, false);
    lab.b.ask(Command::Decide(Some(INPUT)));
    for side in [&lab.a, &lab.b] {
        let end = side.wait_end();
        assert!(!end.started);
        assert!(side.view().online.is_none());
    }
    // Nenhuma proposta de conexão direta.
    assert!(lab.service.counters.get(Count::Posted) <= 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelar_a_entrada_invalida_o_resultado_pendente() {
    let lab = Lab::new().await;
    lab.a.ask(Command::GoOnline(lab.profile.clone()));
    lab.a.ask(Command::GoOffline);
    lab.a.receive(false);
    assert!(lab.a.view().online.is_none());
    assert_eq!(lab.service.counters.get(Count::Renewed), 0);
}

#[test]
fn codigo_omitido_mesmo_no_diagnostico_do_comando() {
    let command = Command::SubmitCode(String::from("123456").into());
    assert!(!format!("{command:?}").contains("123456"));
    let command = Command::ConnectOnline {
        peer: [42; 32],
        reach: Reach::Any,
        video: true,
    };
    assert_eq!(format!("{command:?}"), "Command(..)");
    let view = kkvm_engine::OnlineView {
        stage: AccessStage::Ready,
        visible_until: Some(Instant::now()),
        peers: vec![[42; 32]],
        updating: false,
    };
    assert_eq!(format!("{view:?}"), "OnlineView { peers: 1 }");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "um minuto com o relógio real, exercitado no CI"]
async fn renova_apos_quinze_e_para_ao_perder_o_servidor() {
    let lab = Lab::new().await;
    lab.connect(false);
    begin(&lab.a, &lab.b);
    let start = Instant::now();
    until("duas renovações", || {
        lab.service.counters.get(Count::Renewed) >= 4
    });
    assert!(start.elapsed() >= Duration::from_secs(12));
    for side in [&lab.a, &lab.b] {
        side.wait("extensão da autorização", |v| {
            v.session
                .as_ref()
                .unwrap()
                .until
                .is_some_and(|at| at > start + Duration::from_secs(52))
        });
    }
    let last = Instant::now();
    lab.server.abort();
    while [&lab.a, &lab.b].iter().any(|side| {
        side.view()
            .session
            .as_ref()
            .is_some_and(|s| s.stage == Stage::Active)
    }) {
        assert!(last.elapsed() < Duration::from_secs(45));
        std::thread::sleep(Duration::from_millis(10));
    }
    let elapsed = last.elapsed();
    assert!((Duration::from_secs(40)..=Duration::from_secs(45)).contains(&elapsed));
    println!(
        "Intervalo sem servidor até bloquear a entrada nos dois lados: {} ms",
        elapsed.as_millis()
    );
    // A primeira ponta a vencer pode avisar a outra antes de o segundo prazo vencer.
    let mut expired = false;
    for side in [&lab.a, &lab.b] {
        let end = side.wait_end();
        expired |= end.cause == Cause::LeaseExpired;
        assert!(
            end.cause == Cause::LeaseExpired
                || (end.cause == Cause::PeerStop
                    && end
                        .ending
                        .is_some_and(|e| e.by_peer && e.reason == kkvm_wire::StopReason::Timeout))
        );
        assert!(side.view().online.is_none());
        assert!(side.desk.pressed().is_empty());
    }
    assert!(expired);
}

struct Provider(String);

impl RelayProvider for Provider {
    fn issue(&self, _: Duration) -> Pending<Result<Credential, RelayFailure>> {
        let access = turn::access([self.0.clone()]);
        Box::pin(async move {
            Ok(Credential {
                urls: access.urls,
                username: access.username,
                password: access.credential,
            })
        })
    }

    fn revoke(&self, _: &str) -> Pending<Result<(), RelayFailure>> {
        Box::pin(async { Ok(()) })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reserva_relay_nas_duas_pontas_e_mostra_o_caminho() {
    let station = turn::Station::udp().await;
    let lab = Lab::with_relay(Some(RelaySetup {
        provider: Arc::new(Provider(station.url())),
        per_month: 8,
        per_day: 4,
    }))
    .await;
    lab.invite(Reach::RelayOnly, false);
    lab.b.ask(Command::Decide(Some(INPUT)));
    for side in [&lab.a, &lab.b] {
        let view = side.wait_stage(Stage::Ready);
        assert_eq!(
            view.session.as_ref().unwrap().route,
            Some(RouteKind::Relay(kkvm_net::RelayTransport::Udp))
        );
    }
    assert_eq!(lab.service.counters.get(Count::RelayIssued), 2);
    begin(&lab.a, &lab.b);
    lab.a.desk.tap(A);
    lab.b.wait_seen(&[press(A), release(A)]);
    station.kill();
    let ends = [lab.a.wait_end(), lab.b.wait_end()];
    assert!(ends.iter().all(|e| e.started));
    assert!(
        ends.iter()
            .any(|e| matches!(&e.failure, Some(Failure::Path(t))
        if t.route == Some(RouteKind::Relay(kkvm_net::RelayTransport::Udp))))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn uma_resposta_por_codigo_sem_repetir_apos_entrar() {
    let w = edge::World::start().await;
    let side = Side::new("Mesa");
    w.folder
        .edit(|registry| registry.register(side.id, "Mesa"))
        .unwrap();
    w.restart().await;
    let profile = ServerProfile::loopback(w.port, Some(edge::gate_profile())).unwrap();
    side.ask(Command::GoOnline(profile));
    let challenge = |v: &kkvm_engine::Snapshot| {
        v.online
            .as_ref()
            .is_some_and(|o| o.stage == AccessStage::Code)
    };
    side.wait("pedido de código", challenge);
    side.ask(Command::SubmitCode(String::from("incompleto").into()));
    side.wait("formato errado", |v| challenge(v) && v.notice.is_some());
    assert_eq!(w.gate().count("/entrar"), 0);
    let code = w.gate().next_window();
    side.ask(Command::SubmitCode(code.into()));
    side.wait("autenticação", |v| {
        v.online
            .as_ref()
            .is_some_and(|o| o.stage == AccessStage::Ready)
    });
    side.ask(Command::SubmitCode(w.gate().next_window().into()));
    side.ask(Command::VisibleOnline(true));
    side.wait("visibilidade", |v| {
        v.online.as_ref().unwrap().visible_until.is_some()
    });
    assert_eq!(w.gate().count("/entrar"), 1);
    w.gate().expire();
    side.ask(Command::RefreshOnline);
    let view = side.wait("voltar ao modo local", |v| v.online.is_none());
    assert!(matches!(
        view.notice,
        Some(kkvm_engine::Notice::Problem(Failure::Online(
            kkvm_engine::OnlineError::EdgeExpired
        )))
    ));
}
