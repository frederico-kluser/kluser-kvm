//! Pareamento entre dois motores completos.

use crate::bancada::{Side, connect, paired, until};
use kkvm_engine::{Command, Failure, Notice, Standing};
use kkvm_lan_signaling::LanError;
use kkvm_pairing::PairingError;

/// Os dois mostram o número, que é o mesmo.
fn meet(a: &Side, b: &Side) {
    a.ask(Command::Pair(b.receive(true)));
    let number = |side: &Side| {
        let view = side.wait("número", |v| {
            v.pairing.as_ref().is_some_and(|p| !p.number.is_empty())
        });
        view.pairing.clone().expect("pareamento")
    };
    let (here, there) = (number(a), number(b));
    assert_eq!(here.number, there.number);
    assert_eq!(here.number.len(), 12);
    assert_eq!((&*here.nickname, &*there.nickname), ("Sala", "Mesa"));
}

fn problem(side: &Side) -> Failure {
    let view = side.wait("problema", |v| {
        v.pairing.is_none() && matches!(v.notice, Some(Notice::Problem(_)))
    });
    match view.notice.clone() {
        Some(Notice::Problem(failure)) => failure,
        other => panic!("{other:?}"),
    }
}

fn knows(side: &Side, other: &Side) -> bool {
    side.view()
        .computers
        .iter()
        .any(|c| c.peer == Some(other.id))
}

#[test]
fn as_duas_pessoas_confirmam_em_qualquer_ordem() {
    for visitor_first in [true, false] {
        let (a, b) = (Side::new("Mesa"), Side::new("Sala"));
        meet(&a, &b);
        let (first, second) = if visitor_first { (&a, &b) } else { (&b, &a) };
        first.ask(Command::ConfirmPairing(true));
        first.wait("confirmação daqui", |v| {
            v.pairing.as_ref().is_some_and(|p| p.confirmed_here)
        });
        assert!(!knows(&a, &b) && !knows(&b, &a));
        second.ask(Command::ConfirmPairing(true));
        for (side, other, name) in [(&a, &b, "Sala"), (&b, &a, "Mesa")] {
            let view = side.wait("pareado", |v| {
                v.notice == Some(Notice::Paired(name.into())) && v.pairing.is_none()
            });
            let known = view.computers.iter().find(|c| c.peer == Some(other.id));
            assert_eq!(known.expect("par").standing, Standing::Known);
        }
        // O endereço ficou guardado, e a sessão já funciona.
        connect(&a, &b);
    }
}

#[test]
fn uma_recusa_vale_para_os_dois() {
    for visitor in [true, false] {
        let (a, b) = (Side::new("Mesa"), Side::new("Sala"));
        meet(&a, &b);
        let (refuses, waits) = if visitor { (&a, &b) } else { (&b, &a) };
        waits.ask(Command::ConfirmPairing(true));
        waits.wait("confirmação daqui", |v| {
            v.pairing.as_ref().is_some_and(|p| p.confirmed_here)
        });
        refuses.ask(Command::ConfirmPairing(false));
        assert_eq!(problem(waits), Failure::Pairing(PairingError::Refused));
        refuses.wait("fim", |v| v.pairing.is_none());
        assert!(!knows(&a, &b) && !knows(&b, &a));
    }
}

#[test]
fn quem_visita_desiste_depois_de_confirmar() {
    for closes in [false, true] {
        let (mut a, b) = (Side::new("Mesa"), Side::new("Sala"));
        meet(&a, &b);
        // Tão perto uma da outra que a confirmação pode nem ter saído.
        a.ask(Command::ConfirmPairing(true));
        if closes {
            a.close();
        } else {
            a.ask(Command::ConfirmPairing(false));
            a.wait("fim", |v| v.pairing.is_none());
            assert!(!knows(&a, &b));
        }
        // B fica sabendo, e confirmar depois disso não pareia ninguém.
        assert_eq!(problem(&b), Failure::Pairing(PairingError::Refused));
        b.ask(Command::ConfirmPairing(true));
        b.ask(Command::Dismiss);
        b.wait("aviso fechado", |v| v.notice.is_none());
        assert!(!knows(&b, &a));
    }
}

/// Acontece se um lado esquece o outro, ou desiste no instante em que o outro confirma.
#[test]
fn um_par_que_so_existe_de_um_lado_se_refaz() {
    let [a, b] = paired();
    a.ask(Command::Forget(b.id));
    a.wait("par esquecido", |v| v.computers.is_empty());
    meet(&a, &b);
    for side in [&a, &b] {
        side.ask(Command::ConfirmPairing(true));
    }
    for side in [&a, &b] {
        side.wait("pareado", |v| {
            matches!(v.notice, Some(Notice::Paired(_))) && v.pairing.is_none()
        });
        assert_eq!(side.view().computers.len(), 1);
    }
    connect(&a, &b);
}

#[test]
fn so_pareia_com_quem_abriu_o_pareamento() {
    let (a, b) = (Side::new("Mesa"), Side::new("Sala"));
    a.ask(Command::Pair(b.receive(false)));
    assert_eq!(problem(&a), Failure::Lan(LanError::NotPaired));
    assert!(b.view().pairing.is_none());

    // Um terceiro não interrompe um pareamento em curso.
    let c = Side::new("Outro");
    meet(&a, &b);
    let address = b.view().receiving.as_ref().expect("recepção").addresses[0];
    c.ask(Command::Pair(address));
    assert_eq!(problem(&c), Failure::Lan(LanError::Busy));
    assert!(b.view().pairing.is_some());
}

/// Cada computador novo depende de outro gesto da pessoa.
#[test]
fn a_porta_para_novos_fecha_depois_do_primeiro() {
    let [a, b, c] = ["Mesa", "Sala", "Outro"].map(Side::new);
    meet(&a, &b);
    for side in [&a, &b] {
        side.ask(Command::ConfirmPairing(true));
    }
    let view = b.wait("pareado", |v| matches!(v.notice, Some(Notice::Paired(_))));
    let receiving = view.receiving.as_ref().expect("recepção");
    assert!(!receiving.pairing);
    c.ask(Command::Pair(receiving.addresses[0]));
    assert_eq!(problem(&c), Failure::Lan(LanError::NotPaired));
    assert!(b.view().pairing.is_none());
}

#[test]
fn esquecer_um_par_fecha_a_porta_para_ele() {
    let [a, b] = paired();
    let at = Some(b.receive(false));
    b.ask(Command::Forget(a.id));
    b.wait("par esquecido", |v| v.computers.is_empty());
    a.ask(Command::Connect {
        peer: b.id,
        at,
        video: false,
    });
    let outcome = a.wait_end();
    assert_eq!(outcome.failure, Some(Failure::Lan(LanError::NotPaired)));
    assert!(b.view().session.is_none());
}

#[test]
fn um_desconhecido_aparece_pelo_endereco() {
    let (a, b) = (Side::new("Mesa"), Side::new("Sala"));
    let at = b.receive(true);
    a.ask(Command::Look(at));
    let view = a.wait(
        "o computador",
        |v| matches!(&*v.computers, [c] if c.standing == Standing::Stranger(true)),
    );
    let found = &view.computers[0];
    assert_eq!((found.peer, found.address), (None, Some(at)));

    b.ask(Command::StopReceiving);
    b.wait("porta fechada", |v| v.receiving.is_none());
    until("a porta fechar", || {
        a.ask(Command::Look(at));
        let view = a.wait(
            "resposta",
            |v| matches!(&*v.computers, [c] if c.standing != Standing::Checking),
        );
        view.computers[0].standing == Standing::Silent(LanError::NotReceiving)
    });
}
