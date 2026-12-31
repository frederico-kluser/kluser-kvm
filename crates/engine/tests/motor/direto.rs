//! Acesso por chave em loopback, com cofre, entrada e monitores simulados.

use crate::bancada::{A, BOTH, EXIT, INPUT, SHIFT, Side, begin, press, release, until};
use kkvm_engine::{Command, ImageEnd, ImageStage, Settings, Stage};
use kkvm_identity::{Identity, MemoryVault};
use kkvm_media::End;
use kkvm_pairing::{LanGrant, TrustStore};
use kkvm_platform::{Held, Phase};
use kkvm_session::{Cause, Grants};
use kkvm_wire::VideoEnd;
use kkvm_workbench::Computer;
use tempfile::TempDir;

struct Installation {
    folder: TempDir,
    vault: MemoryVault,
}

impl Installation {
    fn new() -> Self {
        Self {
            folder: tempfile::tempdir().unwrap(),
            vault: MemoryVault::default(),
        }
    }

    fn open(&self) -> Side {
        let (mut computer, mut config) = Computer::new("Sala");
        config.identity = Identity::load_or_create(&self.vault).unwrap();
        computer.id = config.identity.id();
        let path = self.folder.path();
        config.settings = Settings::load(path.join("ajustes.json"));
        config.peers = TrustStore::open(&path.join("pares.json"), computer.id).unwrap();
        (computer, config).into()
    }
}

fn pair(a: &Side, b: &Side) {
    b.ask(Command::Receive { pairing: true });
    let view = b.wait("pareamento aberto", |v| {
        v.receiving.as_ref().is_some_and(|r| r.pairing)
    });
    let address = view.receiving.as_ref().unwrap().addresses[0];
    a.ask(Command::Pair(address));
    let number = |side: &Side| {
        let view = side.wait("número de segurança", |v| {
            v.pairing.as_ref().is_some_and(|p| p.number.len() == 12)
        });
        view.pairing.as_ref().unwrap().number.clone()
    };
    assert!(number(a) == number(b));
    for side in [a, b] {
        side.ask(Command::ConfirmPairing(true));
    }
    for (side, other) in [(a, b), (b, a)] {
        side.wait("chave pareada", |v| {
            v.pairing.is_none() && v.computers.iter().any(|c| c.peer == Some(other.id))
        });
    }
}

fn authorize(a: &Side, b: &Side, grants: Grants) {
    b.ask(Command::DirectAccess(a.id, Some(grants)));
    b.wait("permissão salva", |v| {
        v.direct_access == [(a.id, grants)] && v.pending_display.is_none() && v.trusted_reception
    });
    assert_eq!(b.projector.pickers(), 0);
    assert!(b.view().session.is_none());
}

// Só quem controla manda um comando. A recepção já precisa estar aberta.
fn invite(a: &Side, b: &Side) {
    a.wait("decodificador", |v| v.can_watch);
    let view = b.wait("recepção dos pares", |v| {
        v.can_show && v.receiving.is_some() && !v.locked
    });
    let reception = view.receiving.as_ref().unwrap();
    assert!(view.session.is_none() && view.trusted_reception);
    assert!(reception.until.is_none() && !reception.pairing);
    a.ask(Command::Connect {
        peer: b.id,
        at: Some(reception.addresses[0]),
        video: true,
    });
}

#[test]
fn ao_reabrir_so_o_par_autorizado_ve_a_imagem_e_revogar_encerra_o_controle() {
    let (controller, receiver) = (Installation::new(), Installation::new());
    let (mut a, mut b) = (controller.open(), receiver.open());
    pair(&a, &b);
    authorize(&a, &b, BOTH);
    a.close();
    b.close();

    let (a, mut b) = (controller.open(), receiver.open());
    assert!(b.view().direct_access == [(a.id, BOTH)]);
    invite(&a, &b);
    let view = a.wait_image(ImageStage::Live);
    let session = view.session.as_ref().unwrap();
    assert_eq!(session.stage, Stage::Ready);
    assert_eq!(session.grants, BOTH);
    assert!(!session.proven && session.route.is_none());
    let screen = session.image.screen.as_ref().unwrap();
    assert!(screen.latest().is_some());
    assert!(!b.projector.is_asking());
    begin(&a, &b);
    a.desk.hold(Held::Key(SHIFT), Phase::Down);
    b.wait_seen(&[press(SHIFT)]);
    b.ask(Command::DirectAccess(a.id, None));
    let end = b.wait_end();
    assert_eq!(end.cause, Cause::Revoked);
    let cleanup = end.ending.expect("o próprio agente confirmou a soltura");
    assert_eq!((cleanup.released, cleanup.failed), (1, 0));
    assert!(a.wait_end().started);
    b.wait_seen(&[release(SHIFT)]);
    a.desk.hold(Held::Key(SHIFT), Phase::Up);
    until("apagar a última imagem", || screen.latest().is_none());
    assert!(b.view().direct_access.is_empty());
    b.close();

    let b = receiver.open();
    assert!(b.view().direct_access.is_empty());
    invite(&a, &b);
    b.wait_stage(Stage::Invited);
    assert_eq!(b.projector.pickers(), 0);
    b.ask(Command::Decide(None));
    assert_eq!(a.wait_end().cause, Cause::Refused);
}

#[test]
fn so_entrada_nao_estende_a_imagem_nem_autoriza_outro_par() {
    let receiver = Installation::new();
    let (a, b, c) = (Side::new("Mesa"), receiver.open(), Side::new("Mesa"));
    pair(&a, &b);
    pair(&c, &b);
    authorize(&a, &b, INPUT);
    invite(&c, &b);
    b.wait_stage(Stage::Invited);
    b.ask(Command::Decide(None));
    assert_eq!(c.wait_end().cause, Cause::Refused);
    b.wait_end();

    invite(&a, &b);
    for side in [&a, &b] {
        let view = side.wait_stage(Stage::Ready);
        let session = view.session.as_ref().unwrap();
        assert_eq!(session.grants, INPUT);
        assert_eq!(session.image.stage, ImageStage::Off);
    }
    a.ask(Command::AskImage);
    begin(&a, &b);
    a.desk.tap(A);
    b.wait_seen(&[press(A), release(A)]);
    a.desk.tap(EXIT);
    assert_eq!(a.wait_end().cause, Cause::LocalStop);
    assert!(b.wait_end().is_expected());
    assert_eq!(b.projector.pickers(), 0);
}

#[test]
fn monitor_salvo_ausente_nao_abre_outro_nem_o_seletor() {
    let receiver = Installation::new();
    let (a, mut b) = (Side::new("Mesa"), receiver.open());
    pair(&a, &b);
    authorize(&a, &b, BOTH);
    b.close();

    // O projetor simulado só oferece o monitor de UUID [1; 16].
    let path = receiver.folder.path().join("pares.json");
    let mut peers = TrustStore::open(&path, b.id).unwrap();
    let missing = LanGrant {
        input: true,
        monitor: Some([2; 16]),
    };
    assert!(peers.set_lan_grant(&a.id, Some(missing)).unwrap());
    let b = receiver.open();
    invite(&a, &b);
    for (side, reason) in [
        (&b, ImageEnd::Capture(End::SourceGone)),
        (&a, ImageEnd::There(VideoEnd::Failed)),
    ] {
        side.wait("monitor ausente", |v| {
            v.session
                .as_ref()
                .is_some_and(|s| s.image.stage == ImageStage::Off && s.image.ended == Some(reason))
        });
    }
    assert_eq!(b.projector.pickers(), 0);
    assert!(a.view().session.as_ref().unwrap().image.screen.is_none());
}
