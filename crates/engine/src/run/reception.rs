//! Escuta por código e anúncios de rede, sem iniciar sessões.

use std::path::Path;

use kkvm_discovery::LIFETIME;
use kkvm_identity::MemoryVault;
use kkvm_identity::envelope::seal;
use kkvm_lan_signaling::{Client, Expect};
use kkvm_pairing::{Card, Pairing, Peer};

use super::*;
use crate::Installed;

fn core(path: &Path, me: Identity, peer: Option<PeerId>) -> Core {
    let mut peers = TrustStore::in_memory(me.id());
    if let Some(id) = peer {
        peers
            .add(Peer {
                id,
                nickname: "Sala".into(),
                hint: None,
                paired_at: 0,
            })
            .unwrap();
    }
    let settings = Settings::load(path.to_owned());
    let mut config = Config::new(me, peers, settings, Box::new(Installed(Default::default())));
    config.networks = Arc::new(|| vec![Interface::loopback()]);
    config.port = 0;
    let (inside, _) = tokio::sync::mpsc::unbounded_channel();
    Core::new(config, inside, Arc::default())
}

fn saved() -> Identity {
    Identity::load_or_create(&MemoryVault::with(&[1; 32])).unwrap()
}

#[tokio::test]
async fn renova_o_anuncio_sem_trocar_a_porta_nem_prorrogar_o_pareamento() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("preferencias.json");
    let peer = Identity::ephemeral().id();
    let mut motor = core(&path, saved(), Some(peer));
    motor.obey(Command::TrustedReception(true));
    let initial = motor.snapshot().receiving.unwrap();
    assert!(!initial.pairing && initial.until.is_none());
    for _ in 0..3 {
        let now = Instant::now();
        motor.reception.as_mut().unwrap().due = Some(now);
        motor.maintain_reception(now);
        let due = motor.reception.as_ref().unwrap().due.unwrap();
        assert!(due > now && due < now + LIFETIME);
        assert_eq!(motor.snapshot().receiving.as_ref(), Some(&initial));
    }
    motor.obey(Command::Receive { pairing: true });
    let temporary = motor.snapshot().receiving.unwrap();
    assert!(temporary.pairing);
    motor.maintain_reception(temporary.until.unwrap());
    assert_eq!(motor.snapshot().receiving.unwrap(), initial);
    assert!(motor.session.is_none());
    motor.obey(Command::Forget(peer));
    motor.maintain_reception(Instant::now());
    assert!(motor.reception.is_none());
    assert!(!Settings::load(path).trusted_reception);
}

async fn respond(motor: &mut Core) {
    let request = tokio::time::timeout(Duration::from_secs(10), lan::request(&mut motor.reception))
        .await
        .unwrap();
    motor.requested(request);
}

#[tokio::test]
async fn codigo_sem_cofre_aceita_dois_pareamentos_sem_anuncio_ou_sessao() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("preferencias.json");
    let mut motor = core(&path, Identity::ephemeral(), None);
    motor.maintain_reception(Instant::now());
    assert!(motor.reception.is_none());
    motor.obey(Command::CodeReception(true));
    let initial = motor.snapshot().receiving.unwrap();
    assert!(initial.pairing && initial.until.is_none());
    motor.obey(Command::Rename("Sala".into()));
    for _ in 0..2 {
        motor.maintain_reception(Instant::now() + LIFETIME * 50);
        assert!(motor.snapshot().code_listening);
        assert!(motor.reception.as_mut().unwrap().hide().is_none());
        let guest = Identity::ephemeral();
        let mut client = Client::connect(
            &Interface::loopback(),
            initial.addresses[0],
            &guest,
            Expect::Stranger,
        )
        .await
        .unwrap();
        let card = seal(&guest, &Card::new("Mesa", None, motor.clock.now()));
        let (answer, ()) = tokio::join!(client.ask(Topic::Pair, card.clone()), respond(&mut motor));
        let mut pairing =
            Pairing::begin(&guest, &card, &answer.unwrap(), motor.clock.now()).unwrap();
        assert!(motor.meeting_view().unwrap().number == pairing.number().groups());
        assert!(motor.peers.get(&guest.id()).is_none());
        motor.obey(Command::ConfirmPairing(true));
        let decision = pairing
            .decide_here(&guest, true, motor.clock.now())
            .unwrap();
        let (answer, ()) = tokio::join!(client.ask(Topic::Decide, decision), respond(&mut motor));
        pairing
            .decided_there(&guest, &answer.unwrap(), motor.clock.now())
            .unwrap();
        assert!(motor.peers.get(&guest.id()).is_some());
        assert!(motor.reception.as_mut().unwrap().hide().is_none());
        assert_eq!(motor.snapshot().receiving.as_ref(), Some(&initial));
        assert!(motor.session.is_none() && motor.direct_access().is_empty());
    }
    assert!(!motor.enable_saved_access());
}

#[tokio::test]
async fn salvar_revogar_e_pausar_nao_publicam_o_codigo_nem_o_nome() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("preferencias.json");
    let peer = Identity::ephemeral().id();
    let open = || core(&path, saved(), Some(peer));
    let mut motor = open();
    assert!(!motor.enable_saved_access());
    motor.obey(Command::CodeReception(true));
    let initial = motor.snapshot().receiving;
    assert!(motor.enable_saved_access());
    assert!(motor.snapshot().trusted_reception);
    assert_eq!(motor.snapshot().receiving, initial);
    assert!(motor.reception.as_mut().unwrap().hide().is_none());
    drop(motor);

    let mut motor = open();
    motor.maintain_reception(Instant::now());
    assert!(motor.reception.is_none());
    motor.obey(Command::CodeReception(true));
    motor.obey(Command::TrustedReception(false));
    assert!(!motor.snapshot().trusted_reception);
    assert!(motor.snapshot().code_listening);
    motor.obey(Command::TrustedReception(true));
    motor.obey(Command::Forget(peer));
    assert!(!motor.snapshot().trusted_reception);
    assert!(motor.snapshot().code_listening);
    assert!(motor.reception.as_mut().unwrap().hide().is_none());
    for stop in [Command::StopReceiving, Command::CodeReception(false)] {
        motor.obey(stop);
        motor.maintain_reception(Instant::now() + LIFETIME);
        assert!(motor.reception.is_none());
        motor = open();
        assert!(motor.snapshot().code_paused);
        motor.obey(Command::CodeReception(true));
        assert!(motor.snapshot().code_listening);
        assert!(!Settings::load(path.clone()).code_paused);
    }
}

#[tokio::test]
async fn so_ativar_codigo_restaura_a_autorizacao_depois_de_pausar() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("preferencias.json");
    let peer = Identity::ephemeral().id();
    let grant = kkvm_pairing::LanGrant {
        input: false,
        monitor: Some([7; 16]),
    };
    let open = || {
        let mut motor = core(&path, saved(), Some(peer));
        motor.peers.set_lan_grant(&peer, Some(grant)).unwrap();
        motor
    };
    let mut motor = open();
    motor.obey(Command::CodeReception(true));
    assert!(motor.enable_saved_access());
    assert_eq!(motor.direct_grant(&peer), Some(grant));
    motor.obey(Command::CodeReception(false));
    assert!(motor.direct_grant(&peer).is_none());
    drop(motor);
    let mut motor = open();
    motor.maintain_reception(Instant::now() + LIFETIME);
    assert!(motor.snapshot().code_paused && motor.reception.is_none());
    assert!(motor.direct_grant(&peer).is_none());
    motor.obey(Command::Receive { pairing: false });
    assert!(motor.direct_grant(&peer).is_none());
    motor.obey(Command::CodeReception(true));
    assert_eq!(motor.direct_grant(&peer), Some(grant));
    assert!(motor.snapshot().code_listening);
    assert!(motor.reception.as_mut().unwrap().hide().is_none());
    motor.obey(Command::CodeReception(false));
    motor.obey(Command::DirectAccess(peer, None));
    motor.obey(Command::CodeReception(true));
    assert!(motor.direct_grant(&peer).is_none());
}

#[tokio::test]
async fn janela_com_preferencia_antiga_espera_o_comando_e_a_placa_escolhida() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("preferencias.json");
    let peer = Some(Identity::ephemeral().id());
    core(&path, saved(), peer).obey(Command::TrustedReception(true));
    let mut motor = core(&path, saved(), peer);
    motor.settings.prefer_code();
    motor.maintain_reception(Instant::now());
    assert!(motor.reception.is_none());
    motor.obey(Command::CodeReception(true));
    assert!(motor.snapshot().code_listening);
    motor.obey(Command::Receive { pairing: true });
    let end = motor.snapshot().receiving.unwrap().until.unwrap();
    assert!(!motor.snapshot().code_listening);
    motor.maintain_reception(end);
    assert!(motor.snapshot().code_listening);
    assert!(motor.reception.as_mut().unwrap().hide().is_none());
    let mut other = Interface::loopback();
    other.name = "outra".into();
    motor.networks_are(vec![other.clone()]);
    motor.maintain_reception(Instant::now());
    assert!(motor.reception.is_none());
    motor.obey(Command::Network(other.name));
    motor.maintain_reception(Instant::now());
    assert!(motor.snapshot().code_listening);
    assert!(!motor.snapshot().trusted_reception);
    assert!(motor.reception.as_mut().unwrap().hide().is_none());
}

#[tokio::test]
async fn entrar_no_servidor_suspende_a_escuta_por_codigo() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let folder = tempfile::tempdir().unwrap();
            let path = folder.path().join("preferencias.json");
            let mut motor = core(&path, saved(), None);
            motor.obey(Command::CodeReception(true));
            let server = crate::ServerProfile::loopback(1, None).unwrap();
            motor.obey(Command::GoOnline(server));
            assert!(motor.online.started());
            motor.obey(Command::CodeReception(true));
            motor.maintain_reception(Instant::now());
            assert!(motor.reception.is_none());
            motor.obey(Command::GoOffline);
            motor.maintain_reception(Instant::now());
            assert!(motor.snapshot().code_listening);
            assert!(motor.session.is_none());
        })
        .await;
}

#[tokio::test]
async fn a_preferencia_fica_na_placa_escolhida_e_parar_a_remove() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("preferencias.json");
    let peer = Identity::ephemeral().id();
    let open = || core(&path, saved(), Some(peer));
    open().obey(Command::TrustedReception(true));
    let mut motor = open();
    assert!(motor.snapshot().trusted_reception);
    let mut other = Interface::loopback();
    other.name = "outra".into();
    motor.networks_are(vec![other]);
    motor.maintain_reception(Instant::now());
    assert!(motor.reception.is_none());
    motor.networks_are(vec![Interface::loopback()]);
    motor.maintain_reception(Instant::now());
    assert!(motor.snapshot().receiving.unwrap().until.is_none());
    assert!(motor.session.is_none());
    motor.obey(Command::StopReceiving);
    motor.maintain_reception(Instant::now());
    assert!(motor.reception.is_none());
    assert!(!open().snapshot().trusted_reception);
}

#[tokio::test]
async fn sem_cofre_sem_pares_ou_sem_gravacao_nao_ha_recepcao_continua() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("preferencias.json");
    let invalid = folder.path().join("pasta");
    std::fs::create_dir(&invalid).unwrap();
    let peer = Some(Identity::ephemeral().id());
    for mut motor in [
        core(&path, Identity::ephemeral(), peer),
        core(&path, saved(), None),
        core(&invalid, saved(), peer),
    ] {
        motor.obey(Command::TrustedReception(true));
        motor.maintain_reception(Instant::now());
        assert!(!motor.snapshot().trusted_reception);
        assert!(motor.reception.is_none());
        // A recepção manual ainda termina no prazo original.
        motor.obey(Command::Receive { pairing: true });
        let end = motor.snapshot().receiving.unwrap().until.unwrap();
        motor.maintain_reception(end);
        assert!(motor.reception.is_none());
    }
}
