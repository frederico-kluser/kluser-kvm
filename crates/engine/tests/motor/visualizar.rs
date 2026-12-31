//! Receber imagem sem abrir dispositivos de entrada em nenhum dos dois lados.

use crate::bancada::{A, BOTH, INPUT, Side, press, release, until};
use kkvm_engine::{Command, ImageStage, Stage};
use kkvm_identity::MemoryVault;
use kkvm_pairing::Peer;
use kkvm_platform::{Availability, DeviceError, Function};
use kkvm_session::{Cause, Grants};
use kkvm_wire::PointerMode;
use kkvm_workbench::Computer;

const VIDEO: Grants = Grants {
    input: false,
    video: true,
};

fn pair() -> [Side; 2] {
    let [(a, mut here), (b, mut there)] =
        ["Mesa", "Sala"].map(|name| Computer::with_vault(name, &MemoryVault::default()));
    for (config, other) in [(&mut here, &b), (&mut there, &a)] {
        config
            .peers
            .add(Peer {
                id: other.id,
                nickname: "Par".into(),
                hint: None,
                paired_at: 0,
            })
            .unwrap();
    }
    a.desk
        .refuse(Function::Control, Some(DeviceError::Permission));
    b.desk
        .refuse(Function::Receive, Some(DeviceError::Permission));
    let (a, b) = (Side::from((a, here)), Side::from((b, there)));
    a.wait("decodificador", |v| v.can_watch);
    b.wait("sem permissão para injetar entrada", |v| {
        v.can_show
            && v.abilities.as_ref().is_some_and(|abilities| {
                abilities.list.iter().any(|c| {
                    c.function == Function::Receive && c.availability == Availability::Denied
                })
            })
    });
    [a, b]
}

fn authorize(a: &Side, b: &Side, grants: Grants) {
    b.ask(Command::DirectAccess(a.id, Some(grants)));
    b.wait("acesso salvo", |v| {
        v.direct_access == [(a.id, grants)] && v.receiving.is_some()
    });
}

fn view(a: &Side, b: &Side) {
    a.ask(Command::View {
        peer: b.id,
        at: Some(b.receive(false)),
    });
}

#[test]
fn so_imagem_com_entrada_negada_nos_dois_lados() {
    for saved in [VIDEO, BOTH] {
        let [a, b] = pair();
        authorize(&a, &b, saved);
        view(&a, &b);
        let snapshot = a.wait_image(ImageStage::Live);
        let screen = snapshot
            .session
            .as_ref()
            .unwrap()
            .image
            .screen
            .as_ref()
            .unwrap();
        assert!(screen.latest().is_some());
        assert!(!b.projector.is_asking());
        a.ask(Command::Rehearse);
        a.ask(Command::KeySeen);
        a.ask(Command::Arm(PointerMode::Relative));
        a.desk.tap(A);
        a.wait_seen(&[press(A), release(A)]);
        for side in [&a, &b] {
            let snapshot = side.wait_image(ImageStage::Live);
            let session = snapshot.session.as_ref().unwrap();
            assert_eq!(session.grants, VIDEO);
            assert_eq!(session.stage, Stage::Ready);
            assert!(!session.proven && session.rehearsal.is_none());
            assert!(!side.desk.is_watched());
        }
        b.ask(Command::StopImage);
        assert!(!a.wait_end().started);
        assert!(!b.wait_end().started);
        assert!(b.desk.seen().is_empty());
        until("apagar imagem", || screen.latest().is_none());
    }
}

#[test]
fn so_entrada_nao_autoriza_ver_tela_sem_confirmar() {
    let [a, b] = pair();
    authorize(&a, &b, INPUT);
    view(&a, &b);
    let snapshot = b.wait_stage(Stage::Invited);
    assert_eq!(snapshot.session.as_ref().unwrap().grants, VIDEO);
    assert_eq!(b.projector.pickers(), 0);
    b.ask(Command::Decide(Some(VIDEO)));
    until("seletor", || b.projector.is_asking());
    b.projector.choose(None);
    a.wait_image(ImageStage::Live);
    a.ask(Command::Stop);
    assert!(!b.wait_end().started);
    assert_eq!(b.view().direct_access, [(a.id, INPUT)]);
}

#[test]
fn so_imagem_nao_autoriza_convite_de_controle() {
    let [a, b] = pair();
    authorize(&a, &b, VIDEO);
    a.ask(Command::Connect {
        peer: b.id,
        at: Some(b.receive(false)),
        video: true,
    });
    b.wait_stage(Stage::Invited);
    b.ask(Command::Decide(None));
    assert_eq!(a.wait_end().cause, Cause::Refused);
    assert_eq!(b.projector.pickers(), 0);
}

#[test]
fn por_codigo_so_precisa_guardar_o_monitor_no_primeiro_convite() {
    let [a, b] = pair();
    b.ask(Command::CodeReception(true));
    for first in [true, false] {
        let ready = b.wait("escuta por código", |v| {
            v.code_listening && !v.locked && v.session.is_none()
        });
        let address = ready.receiving.as_ref().unwrap().addresses[0];
        a.ask(Command::View {
            peer: b.id,
            at: Some(address),
        });
        if first {
            let invite = b.wait_stage(Stage::Invited);
            assert_eq!(invite.session.as_ref().unwrap().grants, VIDEO);
            assert!(invite.direct_access.is_empty());
            assert_eq!(b.projector.pickers(), 0);
            b.ask(Command::RememberScreen(a.id));
        }
        for side in [&a, &b] {
            let live = side.wait_image(ImageStage::Live);
            assert_eq!(live.session.as_ref().unwrap().grants, VIDEO);
            assert!(!side.desk.is_watched());
        }
        assert_eq!(b.view().direct_access, [(a.id, VIDEO)]);
        assert!(!b.projector.is_asking());
        a.ask(Command::Stop);
        assert!(!a.wait_end().started);
        assert!(!b.wait_end().started);
    }
}

#[test]
fn decisao_antiga_de_controle_nao_serve_para_um_convite_de_imagem() {
    let [a, b] = pair();
    view(&a, &b);
    b.wait_stage(Stage::Invited);
    b.ask(Command::Decide(Some(BOTH)));
    assert_eq!(a.wait_end().cause, Cause::Refused);
    assert_eq!(b.wait_end().cause, Cause::Refused);
    assert_eq!(b.projector.pickers(), 0);
}
