//! Uma sessão inteira entre dois motores completos.

use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::bancada::{
    A, BOTH, EXIT, INPUT, SHIFT, Side, arm, ask, ask_with_image, begin, connect, controlling,
    group, paired, press, rehearse, release, steady, until,
};
use kkvm_engine::{Command, Failure, Notice, Snapshot, Stage, Standing};
use kkvm_ipc::{Ending, Rehearsal};
use kkvm_lan_signaling::LanError;
use kkvm_platform::{DeviceError, Function, Held, InjectError, Phase};
use kkvm_session::{Cause, Limits, Role};
use kkvm_signaling_protocol::RefusalReason;
use kkvm_wire::{PointerMode, StopReason};

/// Depois do fim, cada computador é de quem está diante dele.
fn both_free(a: &Side, b: &Side) {
    for side in [a, b] {
        until("a soltura", || {
            side.desk.pressed().is_empty() && !side.desk.is_watched()
        });
        side.desk.seen();
        side.desk.tap(A);
        side.wait_seen(&[press(A), release(A)]);
    }
}

#[test]
fn do_pedido_a_tecla_de_saida() {
    let [a, b] = controlling();
    let view = a.view();
    let session = view.session.as_ref().expect("sessão");
    assert_eq!(
        (session.role, &*session.nickname),
        (Role::Controller, "Sala")
    );
    assert_eq!(session.monitors.1.len(), 1);
    // Conectados, não há mais o que anunciar.
    assert!(b.view().receiving.is_none());

    a.desk.tap(A);
    a.desk.motion(2_560, -1_280);
    b.wait_seen(&[press(A), release(A)]);
    until("o ponteiro", || b.desk.cursor() == (2_560, -1_280));
    assert_eq!((a.desk.seen(), a.desk.cursor()), (vec![], (0, 0)));

    a.desk.hold(Held::Key(SHIFT), Phase::Down);
    b.wait_seen(&[press(SHIFT)]);
    a.desk.tap(EXIT);
    let (here, there) = (a.wait_end(), b.wait_end());
    assert_eq!(
        (here.cause, there.cause),
        (Cause::LocalStop, Cause::PeerStop)
    );
    assert!(here.started && here.is_expected() && there.started && there.is_expected());
    assert_eq!(here.to_string(), "Você encerrou o controle.");
    assert_eq!(there.to_string(), "Mesa encerrou o controle.");
    b.wait_seen(&[release(SHIFT)]);
    a.desk.hold(Held::Key(SHIFT), Phase::Up);
    both_free(&a, &b);
}

#[test]
fn quem_recebe_encerra_com_a_tecla_ou_pela_janela() {
    for by_key in [true, false] {
        let [a, b] = controlling();
        a.desk.hold(Held::Key(SHIFT), Phase::Down);
        b.wait_seen(&[press(SHIFT)]);
        if by_key {
            b.desk.tap(EXIT);
        } else {
            b.ask(Command::Stop);
        }
        assert_eq!(a.wait_end().cause, Cause::PeerStop);
        assert_eq!(b.wait_end().cause, Cause::LocalStop);
        a.desk.hold(Held::Key(SHIFT), Phase::Up);
        both_free(&a, &b);
    }
}

#[test]
fn quem_recebe_recusa() {
    let [a, b] = paired();
    ask(&a, &b);
    b.ask(Command::Decide(None));
    let (here, there) = (a.wait_end(), b.wait_end());
    let refused = Failure::Refused(RefusalReason::Declined);
    assert_eq!((here.failure, here.cause), (Some(refused), Cause::Refused));
    assert!(!here.started && !there.started && there.is_expected());
    assert!(!a.desk.is_watched() && !b.desk.is_watched());
}

#[test]
fn quem_pede_desiste_antes_e_depois_da_resposta() {
    let [a, b] = paired();
    ask(&a, &b);
    a.ask(Command::Stop);
    assert_eq!(a.wait_end().cause, Cause::Cancelled);
    assert_eq!(b.wait_end().cause, Cause::PeerStop);

    connect(&a, &b);
    a.ask(Command::Stop);
    assert_eq!(a.wait_end().cause, Cause::Cancelled);
    let there = b.wait_end();
    assert_eq!((there.cause, there.started), (Cause::PeerStop, false));
    assert_eq!(there.to_string(), "Mesa cancelou a sessão.");
    both_free(&a, &b);
}

#[test]
fn a_imagem_e_recusada_sem_recusar_o_controle() {
    let [a, b] = paired();
    ask_with_image(&a, &b);
    assert_eq!(b.view().session.as_ref().expect("sessão").grants, BOTH);
    b.ask(Command::Decide(Some(INPUT)));
    for side in [&a, &b] {
        let view = side.wait_stage(Stage::Ready);
        assert_eq!(view.session.as_ref().expect("sessão").grants, INPUT);
    }
    begin(&a, &b);
    assert_eq!(b.projector.pickers(), 0);
}

#[test]
fn sem_ensaio_da_tecla_o_controle_nao_comeca() {
    let [a, b] = paired();
    connect(&a, &b);
    a.ask(Command::Arm(PointerMode::Relative));
    // Quem recebe também não consegue começar por conta própria.
    b.ask(Command::Arm(PointerMode::Relative));
    let view = rehearse(&a);
    let session = view.session.as_ref().expect("sessão");
    assert_eq!((session.stage, session.proven), (Stage::Ready, true));

    // Um ensaio novo anula o anterior até a tecla ser vista outra vez.
    a.ask(Command::Rehearse);
    let view = a.wait("novo ensaio", |v| {
        v.session
            .as_ref()
            .is_some_and(|s| s.rehearsal == Some(Rehearsal::Listening))
    });
    assert!(!view.session.as_ref().expect("sessão").proven);
    a.ask(Command::Arm(PointerMode::Relative));
    a.desk.tap(EXIT);
    let view = a.wait("tecla de saída comprovada", |v| {
        v.session.as_ref().is_some_and(|s| s.proven)
    });
    assert_eq!(view.session.as_ref().expect("sessão").stage, Stage::Ready);
    arm(&a, &b);
}

#[test]
fn um_terceiro_encontra_o_computador_ocupado() {
    let [a, b, c] = group(["Mesa", "Sala", "Quarto"], Limits::default());
    ask(&a, &b);
    let before = b.view();
    let at = before.receiving.as_ref().map(|r| r.addresses[0]);
    c.ask(Command::Connect {
        peer: b.id,
        at,
        video: false,
    });
    let busy = Failure::Refused(RefusalReason::Busy);
    assert_eq!(c.wait_end().failure, Some(busy));
    assert_eq!(b.view().session, before.session);
    b.ask(Command::Decide(Some(INPUT)));
    a.wait_stage(Stage::Ready);
}

#[test]
fn os_papeis_se_invertem_na_sessao_seguinte() {
    let [a, b] = controlling();
    a.desk.tap(EXIT);
    a.wait_end();
    b.wait_end();
    // Um clique logo depois do fim ainda poderia ser de quem controlava.
    std::thread::sleep(Duration::from_millis(1_100));
    a.desk.seen();
    connect(&b, &a);
    begin(&b, &a);
    b.desk.tap(A);
    a.wait_seen(&[press(A), release(A)]);
    b.desk.tap(EXIT);
    assert_eq!(b.wait_end().cause, Cause::LocalStop);
    assert_eq!(a.wait_end().cause, Cause::PeerStop);
    both_free(&a, &b);
}

#[test]
fn quem_controla_nao_opera_o_programa_do_outro() {
    let [a, b] = controlling();
    let before = b.view();
    b.ask(Command::Forget(a.id));
    b.ask(Command::Rename("Invasor".into()));
    b.ask(Command::Network("outra".into()));
    b.ask(Command::Receive { pairing: true });
    b.ask(Command::Request(Function::ShareScreen));
    a.desk.tap(A);
    b.wait_seen(&[press(A), release(A)]);
    let after = b.view();
    assert_eq!(
        (&after.me, &after.computers),
        (&before.me, &before.computers)
    );
    assert!(after.receiving.is_none());
    b.ask(Command::Stop);
    b.wait_end();
    // Logo depois do fim, ainda não.
    b.ask(Command::Receive { pairing: true });
    b.ask(Command::Dismiss);
    b.wait("aviso fechado", |v| v.outcome.is_none());
    assert!(b.view().receiving.is_none());
    // Quando a tela volta a oferecer, vale.
    b.wait("fim da espera", |v| !v.locked);
    b.ask(Command::Receive { pairing: true });
    b.wait("recepção", |v| v.receiving.is_some());
}

#[test]
fn o_processo_de_quem_recebe_morre_com_uma_tecla_pressionada() {
    let [a, b] = controlling();
    a.desk.hold(Held::Key(SHIFT), Phase::Down);
    b.wait_seen(&[press(SHIFT)]);
    b.kill_process();
    let there = b.wait_end();
    assert_eq!((there.cause, there.ending), (Cause::ProcessLost, None));
    // Outro processo solta o que ficou, e só isso.
    b.wait_seen(&[release(SHIFT)]);
    assert!(!a.wait_end().is_expected());
    a.desk.hold(Held::Key(SHIFT), Phase::Up);
    both_free(&a, &b);
    assert_eq!(b.view().notice, None);
}

#[test]
fn soltura_recusada_e_refeita_quando_o_sistema_deixa() {
    let [a, b] = controlling();
    a.desk.hold(Held::Key(SHIFT), Phase::Down);
    b.wait_seen(&[press(SHIFT)]);
    // Uma janela de administrador passou para a frente.
    b.desk.fail_injection(Some(InjectError::Rejected));
    a.desk.tap(EXIT);
    let there = b.wait_end();
    assert!(there.is_expected(), "{there:?}");
    b.wait("o aviso", |v| v.notice == Some(Notice::StuckKeys));
    assert_eq!(b.desk.pressed(), [Held::Key(SHIFT)]);
    b.desk.fail_injection(None);
    b.wait_seen(&[release(SHIFT)]);
    b.wait("o fim do aviso", |v| v.notice.is_none());
    a.wait_end();
    a.desk.hold(Held::Key(SHIFT), Phase::Up);
    both_free(&a, &b);
}

#[test]
fn o_processo_de_quem_controla_morre() {
    let [a, b] = controlling();
    a.desk.hold(Held::Key(SHIFT), Phase::Down);
    b.wait_seen(&[press(SHIFT)]);
    a.kill_process();
    assert_eq!(a.wait_end().cause, Cause::ProcessLost);
    assert!(!b.wait_end().is_expected());
    b.wait_seen(&[release(SHIFT)]);
    a.desk.hold(Held::Key(SHIFT), Phase::Up);
    both_free(&a, &b);
}

#[test]
fn a_interface_travada_devolve_o_teclado() {
    let [a, b] = controlling();
    a.awake.store(false, Ordering::Relaxed);
    assert_eq!(a.wait_end().cause, Cause::ProcessLost);
    b.wait_end();
    both_free(&a, &b);
}

#[test]
fn fechar_o_programa_encerra_nos_dois() {
    for controller in [true, false] {
        let [mut a, mut b] = controlling();
        a.desk.hold(Held::Key(SHIFT), Phase::Down);
        b.wait_seen(&[press(SHIFT)]);
        let (closes, stays) = if controller {
            (&mut a, &b)
        } else {
            (&mut b, &a)
        };
        closes.close();
        assert_eq!(stays.wait_end().cause, Cause::PeerStop);
        a.desk.hold(Held::Key(SHIFT), Phase::Up);
        both_free(&a, &b);
    }
}

#[test]
fn a_janela_que_sai_da_frente_devolve_o_teclado() {
    let [a, b] = controlling();
    a.ask(Command::Window {
        focused: true,
        visible: false,
    });
    assert_eq!(a.wait_end().failure, Some(Failure::WindowLost));
    b.wait_end();
    both_free(&a, &b);
}

#[test]
fn a_rede_que_some_encerra_sem_procurar_outra() {
    let [a, b] = controlling();
    a.network.store(false, Ordering::Relaxed);
    assert_eq!(a.wait_end().failure, Some(Failure::NetworkGone));
    b.wait_end();
    both_free(&a, &b);
    a.ask(Command::Connect {
        peer: b.id,
        at: None,
        video: false,
    });
    a.wait("aviso", |v| v.notice.is_some());
    assert!(a.view().session.is_none());
}

#[test]
fn sem_permissao_para_receber_o_pedido_e_recusado_com_o_motivo() {
    let [a, b] = paired();
    b.desk
        .refuse(Function::Receive, Some(DeviceError::Permission));
    b.ask(Command::Diagnose);
    b.wait("diagnóstico", |v| {
        v.abilities.as_ref().is_some_and(|a| {
            a.list
                .iter()
                .any(|c| c.function == Function::Receive && c.help.is_some())
        })
    });
    ask(&a, &b);
    b.ask(Command::Decide(Some(INPUT)));
    let unable = Failure::Refused(RefusalReason::Unable);
    assert_eq!(a.wait_end().failure, Some(unable));
    assert_eq!(b.wait_end().failure, Some(Failure::CannotReceive));
}

#[test]
fn a_captura_que_cai_e_informada_nos_dois() {
    let [a, b] = controlling();
    a.desk.change_session();
    let (here, there) = (a.wait_end(), b.wait_end());
    let reason = |ending: Option<Ending>| ending.map(|e| e.reason);
    assert_eq!(reason(here.ending), Some(StopReason::SessionChanged));
    assert_eq!(reason(there.ending), Some(StopReason::SessionChanged));
    both_free(&a, &b);
}

#[test]
fn uma_autorizacao_parada_vence() {
    let limits = Limits {
        // O bastante para a conexão abrir em uma máquina ocupada.
        ready: Duration::from_secs(5),
        ..Limits::default()
    };
    let [a, b] = group(["Mesa", "Sala"], limits);
    connect(&a, &b);
    assert_eq!(a.wait_end().cause, Cause::Expired);
    b.wait_end();
    both_free(&a, &b);
}

#[test]
fn enderecos_sem_ninguem() {
    let [a, b] = paired();
    let at = b.receive(false);
    b.ask(Command::StopReceiving);
    b.wait("porta fechada", |v| v.receiving.is_none());
    let connect = |at| {
        a.ask(Command::Dismiss);
        a.wait("resultado fechado", |v| v.outcome.is_none());
        a.ask(Command::Connect {
            peer: b.id,
            at,
            video: false,
        });
    };
    until("a porta fechar", || {
        connect(Some(at));
        a.wait_end().failure == Some(Failure::Lan(LanError::NotReceiving))
    });
    connect(Some(([192, 0, 2, 1], 9).into()));
    let failure = a.wait_end().failure;
    assert_eq!(failure, Some(Failure::Lan(LanError::OutsideNetwork)));
    // Nunca visto e sem endereço guardado.
    connect(None);
    a.wait("aviso", |v| v.notice.is_some());
    assert!(a.view().session.is_none());
}

#[test]
fn o_endereco_digitado_vale_como_encontrado() {
    let [a, b] = paired();
    let at = b.receive(false);
    a.ask(Command::Look(at));
    let view = a.wait("o computador", |v| {
        v.computers[0].standing == Standing::Available
    });
    assert_eq!(
        (view.computers.len(), view.computers[0].address),
        (1, Some(at))
    );
    a.ask(Command::Connect {
        peer: b.id,
        at: None,
        video: false,
    });
    b.wait_stage(Stage::Invited);
    a.ask(Command::Stop);
    b.wait_end();

    b.ask(Command::Look(at));
    let own = Failure::OwnAddress;
    b.wait("aviso", |v| v.notice == Some(Notice::Problem(own.clone())));
    assert_eq!(b.view().computers.len(), 1);
}

#[test]
fn o_endereco_digitado_sai_da_lista_quando_o_outro_para_de_receber() {
    let [a, b] = paired();
    let ready = |v: &Snapshot| v.computers[0].standing == Standing::Available;
    a.ask(Command::Look(b.receive(false)));
    a.wait("o computador", ready);
    // Continua enquanto alguém recebe ali.
    std::thread::sleep(Duration::from_millis(3_500));
    assert!(ready(&a.view()));
    b.ask(Command::StopReceiving);
    let view = a.wait("sumir", |v| !ready(v));
    assert_eq!(
        (view.computers.len(), view.computers[0].standing),
        (1, Standing::Known)
    );
}

#[test]
fn o_aviso_escondido_encerra_a_recepcao() {
    steady(|| {
        let [a, b] = controlling();
        let window = |visible| {
            b.ask(Command::Window {
                // Quem recebe usa outras janelas à vontade.
                focused: false,
                visible,
            });
        };
        // “Mostrar a área de trabalho” minimiza, e o programa se restaura.
        window(false);
        std::thread::sleep(Duration::from_millis(500));
        window(true);
        std::thread::sleep(Duration::from_millis(3_500));
        a.wait_stage(Stage::Active);
        window(false);
        assert_eq!(b.wait_end().failure, Some(Failure::WarningHidden));
        assert_eq!(a.wait_end().cause, Cause::PeerStop);
        both_free(&a, &b);
    });
}
