//! O adaptador de Wayland inteiro contra um desktop simulado: um barramento D-Bus próprio, um
//! portal falso, um logind falso e um compositor que fala EIS. Nenhum compositor de verdade roda
//! aqui, então estes testes provam o nosso lado da conversa, não o do GNOME ou do KDE.

#![cfg(target_os = "linux")]

mod apoio;

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use apoio::compositor::{Did, Kind, Stream};
use apoio::desktop::{Answer, BOTH, Desktop, Heard, SHORTCUTS, Script, shortcut};
use apoio::logind::{LEAVING, Logind};
use apoio::processo::{Agent, controlling};
use apoio::x::Server;
use apoio::{A, B, F8, Local, Log, SHIFT, Seen, libraries, recorder, report, until, witness};
use kkvm_ipc::{Event, Opening, Order, Rehearsal, Waiting};
use kkvm_platform::{
    Availability, Backend, Cancel, Capture, CaptureOptions, DeviceError, Function, InjectError,
    Injector, KeyUsage, Limitation, Missing, Phase, Purpose, RepeatOwner, ScrollUnit, SessionKind,
    TapState,
};
use kkvm_platform_linux::detect::Environment;
use kkvm_session::Role;
use kkvm_wire::StopReason;
use x11rb::protocol::xproto::GrabStatus;

const CONTROL: CaptureOptions = CaptureOptions {
    purpose: Purpose::Control,
    exit_key: F8,
};

/// Códigos do evdev, que é a língua do compositor.
const KEY_A: u32 = 30;
const KEY_APOSTROPHE: u32 = 40;
const KEY_LEFTSHIFT: u32 = 42;
const KEY_F8: u32 = 66;
const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const BTN_MIDDLE: u32 = 0x112;
/// `BTN_JOYSTICK`, fora do mapa comum.
const UNKNOWN: u32 = 0x120;

fn down(key: KeyUsage) -> Seen {
    Seen::Key(key, Phase::Down, Some(false))
}

fn up(key: KeyUsage) -> Seen {
    Seen::Key(key, Phase::Up, Some(false))
}

/// Começa uma captura em um desktop novo.
fn capture(script: Script) -> Option<(Desktop, Box<dyn Capture>, Log)> {
    let desktop = Desktop::start(script)?;
    let mut capture = desktop.platform().capture().unwrap();
    let (tap, log) = recorder();
    capture.start(CONTROL, tap).unwrap();
    Some((desktop, capture, log))
}

/// A pessoa cruza a borda.
fn cross(desktop: &Desktop, stream: &Stream, log: &Log) {
    desktop.tell("Activated", Some(1));
    stream.activate(1);
    log.engaged();
}

fn injector(desktop: &Desktop) -> Box<dyn Injector> {
    let injector = desktop.platform().injector(&Cancel::default()).unwrap();
    for _ in &desktop.script().kinds {
        // A confirmação de cada dispositivo vem antes de qualquer evento.
        assert!(matches!(desktop.did.next(), Did::Ready(_)));
    }
    injector
}

#[test]
fn o_portal_precisa_oferecer_monitores() {
    for sources in [None, Some(0), Some(2)] {
        let Some(desktop) = Desktop::start(Script {
            sources,
            ..Script::default()
        }) else {
            return;
        };
        let answer = desktop.platform().diagnosis().check(Function::ShareScreen);
        assert_eq!(
            answer.availability,
            Availability::Unavailable(Missing::PortalInterface)
        );
        assert!(desktop.heard.rest().is_empty());
    }
}

#[test]
fn consultar_nao_abre_sessao_nem_pergunta() {
    for version in [1, 2] {
        let script = Script {
            capture: Some(version),
            answer: Answer::Refuse,
            ..Script::default()
        };
        let Some(desktop) = Desktop::start(script) else {
            return;
        };
        let diagnosis = desktop.platform().diagnosis();
        assert_eq!(diagnosis.session(), SessionKind::Wayland);
        let control = diagnosis.check(Function::Control);
        assert_eq!(control.availability, Availability::Unverified);
        assert_eq!(control.backend, Some(Backend::Portal { version }));
        assert_eq!(
            control.limitations,
            [
                Limitation::CrossEdge,
                Limitation::SystemShortcuts,
                Limitation::LocalStateUnknown
            ]
        );
        assert!(control.help.unwrap().contains("borda direita"));
        let receive = diagnosis.check(Function::Receive);
        assert_eq!(receive.availability, Availability::Unverified);
        assert_eq!(receive.backend, Some(Backend::Portal { version: 2 }));
        assert_eq!(
            receive.limitations,
            [Limitation::LocalStateUnknown, Limitation::StopByButton],
            "o atalho ajuda, mas não é uma promessa"
        );
        for function in [Function::Control, Function::Receive] {
            assert_eq!(diagnosis.request(function), diagnosis.check(function));
        }
        let screen = diagnosis.check(Function::ShareScreen);
        assert_eq!(screen.availability, Availability::Unverified);
        assert_eq!(screen.backend, Some(Backend::Portal { version: 4 }));
        assert_eq!(diagnosis.request(Function::ShareScreen), screen);
        assert!(desktop.heard.rest().is_empty(), "consultar não pede nada");
    }
}

/// Quem distribui o programa não precisa exigir nenhuma por causa do adaptador.
#[test]
fn nenhuma_biblioteca_do_sistema_e_carregada() {
    let Some((desktop, _capture, log)) = capture(Script::default()) else {
        return;
    };
    let stream = desktop.armed();
    cross(&desktop, &stream, &log);
    assert_eq!(libraries(), Vec::<String>::new());
}

#[test]
fn sem_portal_que_sirva_a_funcao_nao_existe_e_isso_e_explicado() {
    let without = |script: Script, function, missing| {
        let Some(desktop) = Desktop::start(script) else {
            return;
        };
        let platform = desktop.platform();
        let capability = platform.diagnosis().check(function);
        assert_eq!(
            capability.availability,
            Availability::Unavailable(missing),
            "{function:?}"
        );
        assert!(capability.backend.is_none() && capability.help.unwrap().contains("GNOME"));
        let error = match function {
            Function::Control => platform.capture().err(),
            _ => platform.injector(&Cancel::default()).err(),
        };
        assert_eq!(error, Some(DeviceError::Unsupported));
        assert!(desktop.heard.rest().is_empty());
    };
    let nothing = Script {
        capture: None,
        remote: None,
        ..Script::default()
    };
    without(nothing.clone(), Function::Control, Missing::PortalInterface);
    without(nothing, Function::Receive, Missing::PortalInterface);
    let old = Script {
        remote: Some(1),
        ..Script::default()
    };
    without(old, Function::Receive, Missing::PortalVersion);
    let pointer_only = Script {
        offered: 2,
        ..Script::default()
    };
    without(
        pointer_only.clone(),
        Function::Control,
        Missing::PortalInterface,
    );
    without(pointer_only, Function::Receive, Missing::PortalInterface);
}

/// Até o 48, o GNOME só devolve a entrada se o portal responder. Se ele travasse, a tecla de saída não
/// devolveria nada.
#[test]
fn gnome_que_nao_devolve_sozinho_so_recebe() {
    for (version, controls) in [("46.3", false), ("", false), ("49.0", true), ("50.1", true)] {
        let script = Script {
            gnome: Some(version),
            ..Script::default()
        };
        let Some(desktop) = Desktop::start(script) else {
            return;
        };
        let platform = desktop.platform();
        let diagnosis = platform.diagnosis();
        let control = diagnosis.check(Function::Control);
        if controls {
            assert_eq!(control.availability, Availability::Unverified, "{version}");
        } else {
            assert_eq!(
                control.availability,
                Availability::Unavailable(Missing::SystemVersion),
                "{version}"
            );
            assert!(control.help.unwrap().contains("GNOME") && control.backend.is_none());
        }
        let refused = platform.capture().err();
        let expected = (!controls).then_some(DeviceError::Unsupported);
        assert_eq!(refused, expected, "{version}");
        let receive = diagnosis.check(Function::Receive);
        assert_eq!(receive.availability, Availability::Unverified, "{version}");
        drop(injector(&desktop));
    }
    // Um desktop que se declara GNOME e não diz a versão.
    let Some(desktop) = Desktop::start(Script::default()) else {
        return;
    };
    let platform = kkvm_platform_linux::open(Environment {
        desktop: Some("ubuntu:GNOME".into()),
        ..desktop.environment()
    });
    assert_eq!(platform.capture().err(), Some(DeviceError::Unsupported));
}

/// O programa desiste do diagnóstico em 15 s. Um portal mudo não pode gastar o prazo dele uma vez por
/// função.
#[test]
fn portal_mudo_so_e_esperado_uma_vez() {
    let Some(desktop) = Desktop::start(Script::default()) else {
        return;
    };
    let diagnosis = desktop.platform().diagnosis();
    let _frozen = desktop.bus.freeze();
    let start = Instant::now();
    for function in [Function::Control, Function::Receive] {
        assert_eq!(
            diagnosis.check(function).availability,
            Availability::Unavailable(Missing::PortalInterface)
        );
    }
    assert!(start.elapsed() < Duration::from_secs(15));
}

/// Em uma sessão Wayland, um servidor X11 ao lado é o XWayland: controlar por ele daria a impressão
/// falsa de controlar a sessão inteira.
#[test]
fn sem_barramento_nada_cai_para_o_x11() {
    let Some(server) = Server::start() else {
        return;
    };
    let platform = kkvm_platform_linux::open(Environment {
        session_type: Some("wayland".into()),
        ..server.environment()
    });
    let diagnosis = platform.diagnosis();
    assert_eq!(diagnosis.session(), SessionKind::Wayland);
    for function in [Function::Control, Function::Receive] {
        assert_eq!(
            diagnosis.check(function).availability,
            Availability::Unavailable(Missing::PortalInterface)
        );
    }
    assert_eq!(platform.capture().err(), Some(DeviceError::Unsupported));
    let injector = platform.injector(&Cancel::default());
    assert_eq!(injector.err(), Some(DeviceError::Unsupported));
    assert_eq!(platform.local_watch().err(), Some(DeviceError::Unsupported));
    assert_eq!(server.client().try_keyboard(), GrabStatus::SUCCESS);
}

#[test]
fn ensaio_da_tecla_e_recusado() {
    let Some(desktop) = Desktop::start(Script::default()) else {
        return;
    };
    let mut capture = desktop.platform().capture().unwrap();
    let options = CaptureOptions {
        purpose: Purpose::Rehearsal,
        ..CONTROL
    };
    assert_eq!(
        capture.start(options, recorder().0),
        Err(DeviceError::Unsupported)
    );
    assert!(desktop.heard.rest().is_empty());
}

#[test]
fn so_comeca_quando_portal_e_fluxo_falam_da_mesma_ativacao() {
    for (version, portal_first) in [(1, true), (1, false), (2, true), (2, false)] {
        let script = Script {
            capture: Some(version),
            ..Script::default()
        };
        let Some((desktop, mut capture, log)) = capture(script) else {
            return;
        };
        let (heard, _) = desktop.heard.until(&Heard::Enabled);
        assert_eq!(
            heard,
            [
                Heard::Session,
                Heard::Asked(BOTH),
                Heard::Barriers(vec![(1_920, 0, 1_920, 1_079)]),
                Heard::Enabled,
            ]
        );
        let stream = desktop.stream();
        if portal_first {
            desktop.tell("Activated", Some(7));
            stream.activate(7);
        } else {
            stream.activate(7);
            desktop.tell("Activated", Some(7));
        }
        log.engaged();
        stream.key(KEY_LEFTSHIFT, true);
        assert_eq!(log.until(down(SHIFT)), [down(SHIFT)]);
        capture.release();
        let (heard, _) = desktop.heard.until(&Heard::Left);
        assert_eq!(
            heard,
            [
                Heard::Released(Some(7)),
                Heard::Disabled,
                Heard::Closed,
                Heard::Left
            ]
        );
        capture.stop();
        assert_eq!(
            log.rest(),
            [up(SHIFT)],
            "quem pediu o fim não é avisado dele"
        );
        desktop.did.until(&Did::Gone);
    }
}

#[test]
fn entrada_chega_na_lingua_comum() {
    let Some((desktop, _capture, log)) = capture(Script::default()) else {
        return;
    };
    let stream = desktop.armed();
    cross(&desktop, &stream, &log);
    stream.key(KEY_LEFTSHIFT, true);
    stream.key(KEY_A, true);
    stream.key(KEY_A, true);
    stream.key(KEY_A, false);
    stream.key(KEY_LEFTSHIFT, false);
    // Arraste com o botão direito.
    stream.button(BTN_RIGHT, true);
    stream.motion(1.5, -0.25);
    stream.button(BTN_RIGHT, false);
    // Quatro oitavos de subpixel só aparecem somados.
    for _ in 0..4 {
        stream.motion(1.0 / 1_024.0, 0.0);
    }
    stream.notches(0, 120);
    stream.notches(-240, 0);
    stream.scroll(0.0, -2.5);
    stream.key(UNKNOWN, true);
    stream.key(UNKNOWN, false);
    stream.button(BTN_LEFT, true);
    assert_eq!(
        log.until(Seen::Button(1, Phase::Down)),
        [
            down(SHIFT),
            down(A),
            Seen::Key(A, Phase::Down, Some(true)),
            up(A),
            up(SHIFT),
            Seen::Button(2, Phase::Down),
            Seen::Motion(384, -64),
            Seen::Button(2, Phase::Up),
            Seen::Motion(1, 0),
            Seen::Scroll(0, -120, ScrollUnit::Notch120),
            Seen::Scroll(-240, 0, ScrollUnit::Notch120),
            Seen::Scroll(0, 640, ScrollUnit::Subpixel),
            Seen::Unmapped,
            Seen::Button(1, Phase::Down),
        ]
    );
}

#[test]
fn tecla_de_saida_devolve_e_so_depois_conta() {
    let Some((desktop, _capture, log)) = capture(Script::default()) else {
        return;
    };
    let stream = desktop.armed();
    cross(&desktop, &stream, &log);
    stream.key(KEY_A, true);
    stream.key(KEY_F8, true);
    stream.key(KEY_A, false);
    assert_eq!(
        log.until(up(A)),
        [
            down(A),
            down(F8),
            Seen::State(TapState::Disengaged),
            up(F8),
            up(A)
        ]
    );
    let (heard, _) = desktop.heard.until(&Heard::Left);
    assert_eq!(heard[..2], [Heard::Released(Some(1)), Heard::Disabled]);
    assert!(log.rest().is_empty());
}

/// Entre o compositor reter a entrada e o portal contar, a pessoa já pode sair.
#[test]
fn tecla_de_saida_vale_antes_de_a_captura_ficar_ativa() {
    let Some((desktop, _capture, log)) = capture(Script::default()) else {
        return;
    };
    let stream = desktop.armed();
    stream.activate(3);
    stream.key(KEY_A, true);
    stream.key(KEY_F8, true);
    assert_eq!(
        log.until(up(F8)),
        [down(F8), Seen::State(TapState::Disengaged), up(F8)]
    );
    assert_eq!(
        desktop.heard.until(&Heard::Disabled).0,
        [Heard::Released(Some(3)), Heard::Disabled]
    );
}

/// O processo só passa a consumir depois que o outro computador responde, e a pessoa não para o
/// mouse para esperar.
#[test]
fn entrada_durante_a_espera_nao_encerra() {
    let Some(desktop) = Desktop::start(Script::default()) else {
        return;
    };
    let mut capture = desktop.platform().capture().unwrap();
    let (tap, log) = recorder();
    tap.refuse(true);
    capture.start(CONTROL, tap.clone()).unwrap();
    let stream = desktop.armed();
    cross(&desktop, &stream, &log);
    stream.motion(5.0, 0.0);
    stream.notches(0, 120);
    stream.key(KEY_A, true);
    log.until(down(A));
    until("tecla percebida", || !capture.is_neutral());
    stream.key(KEY_A, false);
    log.until(up(A));
    until("tecla solta", || capture.is_neutral());
    tap.refuse(false);
    stream.motion(1.0, 0.0);
    log.until(Seen::Motion(256, 0));
    assert!(desktop.heard.rest().is_empty(), "nada foi devolvido");
    // Quem consumia e parou de consumir não quer mais a entrada.
    tap.refuse(true);
    stream.motion(1.0, 0.0);
    log.until(Seen::State(TapState::Disengaged));
    desktop.heard.until(&Heard::Released(Some(1)));
}

#[test]
fn ativacao_pela_metade_nao_vale() {
    type Half = fn(&Desktop, &Stream);
    let halves: [(&str, Half); 4] = [
        ("só o portal", |desktop, _| {
            desktop.tell("Activated", Some(5));
        }),
        ("só o fluxo", |_, stream| {
            stream.activate(5);
            stream.key(KEY_A, true);
        }),
        ("sem teclado", |desktop, stream| {
            desktop.tell("Activated", Some(5));
            stream.start(Kind::Pointer, 5);
            stream.motion(1.0, 1.0);
        }),
        ("números diferentes", |desktop, stream| {
            desktop.tell("Activated", Some(5));
            stream.activate(4);
            stream.key(KEY_A, true);
        }),
    ];
    for (name, half) in halves {
        let Some((desktop, _capture, log)) = capture(Script::default()) else {
            return;
        };
        let stream = desktop.armed();
        half(&desktop, &stream);
        let lost = Seen::State(TapState::Lost(DeviceError::Lost));
        assert_eq!(log.until(lost), [lost], "{name}");
        let (heard, _) = desktop.heard.until(&Heard::Left);
        assert_eq!(
            heard[..2],
            [Heard::Released(Some(5)), Heard::Disabled],
            "{name}"
        );
    }
}

#[test]
fn qualquer_fim_devolve_o_uso_local_e_nada_retoma() {
    type End = fn(&Desktop, &Stream);
    const LOST: TapState = TapState::Lost(DeviceError::Lost);
    let ends: [(&str, End, TapState); 10] = [
        (
            "desativada",
            |d, _| d.tell("Deactivated", Some(1)),
            TapState::Disengaged,
        ),
        (
            "desligada",
            |d, _| d.tell("Disabled", None),
            TapState::Disengaged,
        ),
        ("fluxo parado", |_, s| s.deactivate(), TapState::Disengaged),
        (
            "outros monitores",
            |d, _| d.tell("ZonesChanged", None),
            LOST,
        ),
        ("sessão fechada", |d, _| d.close_session(), LOST),
        ("portal caiu", |d, _| d.crash(), LOST),
        ("fluxo encerrado", |_, s| s.disconnect(), LOST),
        ("teclado removido", |_, s| s.remove(Kind::Keyboard), LOST),
        ("ponteiro pausado", |_, s| s.pause(Kind::Pointer), LOST),
        ("assento removido", |_, s| s.remove_seat(), LOST),
    ];
    for (name, end, state) in ends {
        let Some((desktop, mut capture, log)) = capture(Script::default()) else {
            return;
        };
        let stream = desktop.armed();
        cross(&desktop, &stream, &log);
        stream.key(KEY_LEFTSHIFT, true);
        log.until(down(SHIFT));
        end(&desktop, &stream);
        assert_eq!(
            log.until(up(SHIFT)),
            [Seen::State(state), up(SHIFT)],
            "{name}"
        );
        let (did, _) = desktop.did.until(&Did::Gone);
        // Sem a despedida, o KWin de verdade não percebe que o fluxo acabou.
        assert!(
            name == "fluxo encerrado" || did.contains(&Did::Disconnect),
            "{name}: {did:?}"
        );
        if name != "portal caiu" {
            let (heard, _) = desktop.heard.until(&Heard::Left);
            assert_eq!(
                heard[..2],
                [Heard::Released(Some(1)), Heard::Disabled],
                "{name}"
            );
        }
        capture.stop();
        assert!(log.rest().is_empty(), "{name}: nada depois do fim");
    }
}

#[test]
fn fim_enquanto_armada_tambem_e_avisado() {
    type End = fn(&Desktop, &Stream);
    let ends: [(&str, End); 4] = [
        ("outros monitores", |d, _| d.tell("ZonesChanged", None)),
        ("sessão fechada", |d, _| d.close_session()),
        ("portal caiu", |d, _| d.crash()),
        ("fluxo encerrado", |_, s| s.disconnect()),
    ];
    for (name, end) in ends {
        let Some((desktop, _capture, log)) = capture(Script::default()) else {
            return;
        };
        let stream = desktop.armed();
        end(&desktop, &stream);
        let lost = Seen::State(TapState::Lost(DeviceError::Lost));
        assert_eq!(log.until(lost), [lost], "{name}");
        desktop.did.until(&Did::Gone);
    }
}

/// O compositor pode ter ligado as barreiras antes de o portal responder.
#[test]
fn desistir_no_meio_da_armacao_tambem_se_despede() {
    let Some((desktop, mut capture, log)) = capture(Script {
        mute: true,
        ..Script::default()
    }) else {
        return;
    };
    desktop.armed();
    capture.release();
    let (did, _) = desktop.did.until(&Did::Gone);
    assert!(did.contains(&Did::Disconnect), "{did:?}");
    desktop.heard.until(&Heard::Left);
    capture.stop();
    assert!(log.rest().is_empty(), "quem pediu o fim não é avisado dele");
}

#[test]
fn concessao_incompleta_nao_arma() {
    let refused = Script {
        answer: Answer::Refuse,
        ..Script::default()
    };
    let granted = |devices| Script {
        answer: Answer::Grant(devices),
        ..Script::default()
    };
    let kinds = |kind| Script {
        kinds: vec![kind],
        ..Script::default()
    };
    let cases = [
        ("recusa", refused, DeviceError::Declined),
        ("só teclado", granted(1), DeviceError::Partial),
        ("só ponteiro", granted(2), DeviceError::Partial),
        (
            "fluxo sem ponteiro",
            kinds(Kind::Keyboard),
            DeviceError::Partial,
        ),
        (
            "fluxo sem teclado",
            kinds(Kind::Pointer),
            DeviceError::Partial,
        ),
        (
            "barreiras recusadas",
            Script {
                refuses: |_| true,
                ..Script::default()
            },
            DeviceError::Unsupported,
        ),
        (
            "sem monitores",
            Script {
                zones: Vec::new(),
                ..Script::default()
            },
            DeviceError::Unsupported,
        ),
        // A biblioteca do portal entra em pânico, e nem assim alguém fica preso.
        (
            "fora do protocolo",
            Script {
                broken: true,
                ..Script::default()
            },
            DeviceError::Lost,
        ),
    ];
    let check = |version, name: &str, script: &Script, error| {
        let script = Script {
            capture: Some(version),
            ..script.clone()
        };
        let Some((desktop, _capture, log)) = capture(script) else {
            return;
        };
        assert_eq!(log.lost(), error, "{name}, versão {version}");
        let (heard, _) = desktop.heard.until(&Heard::Left);
        assert!(!heard.contains(&Heard::Enabled), "{name}: {heard:?}");
        assert!(log.rest().is_empty());
    };
    // Ao mesmo tempo, porque alguns casos esperam o prazo do fluxo vencer.
    std::thread::scope(|scope| {
        for (name, script, error) in &cases {
            for version in [1, 2] {
                scope.spawn(move || check(version, name, script, *error));
            }
        }
    });
}

#[test]
fn barreira_fica_so_na_borda_de_fora() {
    let side_by_side = vec![(1_920, 1_080, 0, 0), (2_560, 1_440, 1_920, -200)];
    let stacked = vec![(1_920, 1_080, 0, 0), (1_920, 1_080, 0, 1_080)];
    for (zones, expected) in [
        (side_by_side, vec![(4_480, -200, 4_480, 1_239)]),
        (
            stacked.clone(),
            vec![(1_920, 0, 1_920, 1_079), (1_920, 1_080, 1_920, 2_159)],
        ),
    ] {
        let script = Script {
            zones,
            ..Script::default()
        };
        let Some((desktop, _capture, _log)) = capture(script) else {
            return;
        };
        let (heard, _) = desktop.heard.until(&Heard::Enabled);
        assert_eq!(heard[2], Heard::Barriers(expected));
    }
    // Uma barreira aceita já dá por onde começar.
    let script = Script {
        zones: stacked,
        refuses: |line| line.1 == 0,
        ..Script::default()
    };
    let Some((desktop, _capture, log)) = capture(script) else {
        return;
    };
    let stream = desktop.armed();
    cross(&desktop, &stream, &log);
}

/// Trocar o mapa de teclado faz o compositor recriar o dispositivo.
#[test]
fn teclado_trocado_enquanto_armada_nao_atrapalha() {
    let Some((desktop, _capture, log)) = capture(Script::default()) else {
        return;
    };
    let stream = desktop.armed();
    stream.remove(Kind::Keyboard);
    stream.add(Kind::Keyboard);
    // O aviso do portal vem por outro caminho e poderia passar à frente da troca.
    stream.ask();
    desktop.did.until(&Did::Answered);
    cross(&desktop, &stream, &log);
    stream.key(KEY_A, true);
    log.until(down(A));
}

#[test]
fn saida_vence_uma_ativacao_que_chega_junto() {
    let Some((desktop, mut capture, log)) = capture(Script::default()) else {
        return;
    };
    let stream = desktop.armed();
    capture.release();
    desktop.tell("Activated", Some(1));
    stream.activate(1);
    stream.key(KEY_A, true);
    desktop.did.until(&Did::Gone);
    desktop.heard.until(&Heard::Left);
    capture.stop();
    assert!(log.rest().is_empty(), "a ativação atrasada foi descartada");
}

#[test]
fn captura_pode_ser_refeita_no_mesmo_objeto() {
    let Some(desktop) = Desktop::start(Script::default()) else {
        return;
    };
    let mut capture = desktop.platform().capture().unwrap();
    for _ in 0..2 {
        let (tap, log) = recorder();
        capture.start(CONTROL, tap).unwrap();
        let stream = desktop.armed();
        cross(&desktop, &stream, &log);
        desktop.tell("Deactivated", Some(1));
        log.until(Seen::State(TapState::Disengaged));
        desktop.heard.until(&Heard::Left);
    }
}

#[test]
fn desistir_durante_o_dialogo_fecha_o_dialogo() {
    let script = Script {
        answer: Answer::Silence,
        ..Script::default()
    };
    let Some((desktop, mut capture, log)) = capture(script.clone()) else {
        return;
    };
    desktop.heard.until(&Heard::Asked(BOTH));
    capture.stop();
    desktop.heard.until(&Heard::Left);
    assert!(log.rest().is_empty());

    let Some(desktop) = Desktop::start(script) else {
        return;
    };
    let (platform, cancel) = (desktop.platform(), Cancel::default());
    let quitter = cancel.clone();
    let asking = std::thread::spawn(move || platform.injector(&quitter).err());
    desktop.heard.until(&Heard::Asked(BOTH));
    assert!(!asking.is_finished(), "o diálogo ainda está aberto");
    cancel.cancel();
    assert_eq!(asking.join().unwrap(), Some(DeviceError::Declined));
    desktop.heard.until(&Heard::Left);
}

#[test]
fn bloqueio_troca_e_suspensao_encerram_tudo() {
    for event in LEAVING {
        let Some(desktop) = Desktop::start(Script::default()) else {
            return;
        };
        let address = desktop.bus.address.clone();
        let logind = Logind::start(&desktop.runtime, &address, true, false);
        let platform = kkvm_platform_linux::open(Environment {
            system_bus: Some(address),
            ..desktop.environment()
        });

        let mut capture = platform.capture().unwrap();
        let (tap, log) = recorder();
        capture.start(CONTROL, tap).unwrap();
        logind.watched();
        let stream = desktop.armed();
        cross(&desktop, &stream, &log);
        stream.key(KEY_A, true);
        log.until(down(A));
        logind.emit(&desktop.runtime, event);
        let changed = Seen::State(TapState::Lost(DeviceError::SessionChanged));
        assert_eq!(log.until(up(A)), [changed, up(A)], "{event:?}");
        let (heard, _) = desktop.heard.until(&Heard::Left);
        assert_eq!(heard[..2], [Heard::Released(Some(1)), Heard::Disabled]);
        desktop.did.until(&Did::Gone);

        let mut injector = platform.injector(&Cancel::default()).unwrap();
        logind.watched();
        injector.key(SHIFT, Phase::Down, false).unwrap();
        logind.emit(&desktop.runtime, event);
        let (did, _) = desktop.did.until(&Did::Gone);
        assert!(did.contains(&Did::Key(KEY_LEFTSHIFT, false)), "{did:?}");
        assert_eq!(
            injector.key(A, Phase::Down, false),
            Err(InjectError::Lost),
            "{event:?}"
        );
        desktop.heard.until(&Heard::Left);

        let mut watch = platform.local_watch().unwrap();
        let (sink, seen) = witness();
        watch.start(sink).unwrap();
        logind.watched();
        logind.emit(&desktop.runtime, event);
        assert_eq!(
            seen.recv_timeout(apoio::PATIENCE),
            Ok(Local::SessionChanged)
        );
    }
}

#[test]
fn com_a_sessao_ja_bloqueada_nada_comeca() {
    for (active, locked) in [(false, false), (true, true)] {
        let Some(desktop) = Desktop::start(Script::default()) else {
            return;
        };
        let address = desktop.bus.address.clone();
        let _logind = Logind::start(&desktop.runtime, &address, active, locked);
        let platform = kkvm_platform_linux::open(Environment {
            system_bus: Some(address),
            ..desktop.environment()
        });
        let mut capture = platform.capture().unwrap();
        let (tap, log) = recorder();
        capture.start(CONTROL, tap).unwrap();
        assert_eq!(log.lost(), DeviceError::SessionChanged);
    }
}

#[test]
fn aplica_teclado_e_mouse_sem_pedir_tela() {
    let Some(desktop) = Desktop::start(Script::default()) else {
        return;
    };
    let mut injector = injector(&desktop);
    assert_eq!(
        desktop.heard.rest(),
        [Heard::Session, Heard::Asked(BOTH)],
        "só teclado e ponteiro foram pedidos"
    );
    assert_eq!(injector.repeat(), RepeatOwner::System);
    assert_eq!(
        injector.limitations(),
        [Limitation::LocalStateUnknown, Limitation::StopByButton]
    );
    assert_eq!(injector.held_locally(A), None);

    injector.key(SHIFT, Phase::Down, false).unwrap();
    injector.key(A, Phase::Down, false).unwrap();
    // Uma descida repetida e uma soltura do que não desceu não chegam ao compositor.
    injector.key(A, Phase::Down, false).unwrap();
    injector.key(B, Phase::Up, false).unwrap();
    injector.key(A, Phase::Up, false).unwrap();
    injector.key(SHIFT, Phase::Up, false).unwrap();
    let unmapped = KeyUsage::keyboard(0xFFFF);
    assert_eq!(
        injector.key(unmapped, Phase::Down, false),
        Err(InjectError::Unmapped)
    );
    // Arraste.
    injector.button(1, Phase::Down).unwrap();
    injector.move_by(384, -64).unwrap();
    injector.button(1, Phase::Up).unwrap();
    injector.button(3, Phase::Down).unwrap();
    injector.button(3, Phase::Up).unwrap();
    injector.scroll(0, 120, ScrollUnit::Notch120).unwrap();
    injector.scroll(-256, 640, ScrollUnit::Subpixel).unwrap();
    injector.flush().unwrap();
    let (did, _) = desktop.did.until(&Did::Scroll(-1.0, -2.5));
    let frame = did.iter().filter(|did| matches!(did, Did::Frame(_)));
    assert_eq!(frame.count(), 10, "cada evento fecha o próprio grupo");
    let did: Vec<_> = did
        .into_iter()
        .filter(|did| !matches!(did, Did::Frame(_)))
        .collect();
    assert_eq!(
        did,
        [
            Did::Start(Kind::Keyboard, 1),
            Did::Key(KEY_LEFTSHIFT, true),
            Did::Key(KEY_A, true),
            Did::Key(KEY_A, false),
            Did::Key(KEY_LEFTSHIFT, false),
            Did::Start(Kind::Pointer, 2),
            Did::Button(BTN_LEFT, true),
            Did::Motion(1.5, -0.25),
            Did::Button(BTN_LEFT, false),
            Did::Button(BTN_MIDDLE, true),
            Did::Button(BTN_MIDDLE, false),
            Did::Notches(0, -120),
            Did::Scroll(-1.0, -2.5),
        ]
    );
}

#[test]
fn posicao_absoluta_so_dentro_de_uma_regiao() {
    let script = Script {
        regions: vec![(1_920, 0, 2_560, 1_440, 1.5), (0, 0, 1_920, 1_080, 1.0)],
        ..Script::default()
    };
    let Some(desktop) = Desktop::start(script) else {
        return;
    };
    let mut injector = injector(&desktop);
    let monitors = injector.monitors();
    let shapes: Vec<_> = monitors
        .iter()
        .map(|m| (m.index, m.x, m.width, m.height, m.scale_milli))
        .collect();
    assert_eq!(
        shapes,
        [(0, 0, 1_920, 1_080, 1_000), (1, 1_920, 2_560, 1_440, 1_500)]
    );
    injector.move_to(1, u32::MAX, 0).unwrap();
    injector.move_to(0, 0, u32::MAX).unwrap();
    let (did, _) = desktop.did.until(&Did::Absolute(0.0, 1_079.0));
    assert!(did.contains(&Did::Absolute(4_479.0, 0.0)), "{did:?}");
    assert_eq!(injector.move_to(2, 0, 0), Err(InjectError::Rejected));

    // Com outro arranjo de monitores, o compositor troca o dispositivo.
    let stream = desktop.stream();
    stream.remove(Kind::Absolute);
    until("arranjo antigo esquecido", || {
        injector.monitors().is_empty()
    });
    stream.add(Kind::Absolute);
    until("arranjo novo", || injector.monitors().len() == 2);
    injector.move_to(0, 0, 0).unwrap();
    desktop.did.until(&Did::Absolute(0.0, 0.0));
}

#[test]
fn sem_posicao_absoluta_o_movimento_e_so_relativo() {
    let script = Script {
        kinds: vec![Kind::Pointer, Kind::Keyboard],
        ..Script::default()
    };
    let Some(desktop) = Desktop::start(script) else {
        return;
    };
    let mut injector = injector(&desktop);
    assert!(injector.monitors().is_empty());
    assert_eq!(
        injector.limitations(),
        [
            Limitation::LocalStateUnknown,
            Limitation::StopByButton,
            Limitation::RelativeOnly
        ]
    );
    assert_eq!(injector.move_to(0, 0, 0), Err(InjectError::Rejected));
    injector.move_by(256, 0).unwrap();
    desktop.did.until(&Did::Motion(1.0, 0.0));
}

/// Sem nada pressionado, a aplicação espera o dispositivo que o compositor está trocando.
#[test]
fn dispositivo_que_volta_continua() {
    // Uma pausa da máquina maior que o prazo do adaptador não prova nada, e o ensaio recomeça.
    until("dispositivo de volta a tempo", || {
        let Some(desktop) = Desktop::start(Script::default()) else {
            return true;
        };
        let mut injector = injector(&desktop);
        let stream = desktop.stream();
        injector.move_by(256, 0).unwrap();
        desktop.did.until(&Did::Motion(1.0, 0.0));
        stream.pause(Kind::Pointer);
        stream.remove(Kind::Absolute);
        until("pausa percebida", || injector.monitors().is_empty());
        let returning = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            stream.resume(Kind::Pointer);
        });
        let moved = injector.move_by(512, 0);
        returning.join().unwrap();
        if moved.is_ok() {
            let (did, _) = desktop.did.until(&Did::Motion(2.0, 0.0));
            assert!(did.contains(&Did::Start(Kind::Pointer, 2)), "{did:?}");
        }
        moved.is_ok()
    });
}

/// Se uma tecla estava pressionada nele, ninguém sabe mais o estado dela.
#[test]
fn dispositivo_que_leva_uma_tecla_encerra() {
    let Some(desktop) = Desktop::start(Script::default()) else {
        return;
    };
    let mut injector = injector(&desktop);
    injector.key(A, Phase::Down, false).unwrap();
    desktop.did.until(&Did::Key(KEY_A, true));
    desktop.stream().remove(Kind::Keyboard);
    let (did, _) = desktop.did.until(&Did::Gone);
    assert!(did.contains(&Did::Disconnect), "{did:?}");
    assert_eq!(injector.move_by(256, 0), Err(InjectError::Lost));
    assert_eq!(
        desktop.heard.until(&Heard::Left).0[2..],
        [Heard::Closed, Heard::Left]
    );
}

#[test]
fn dispositivo_que_some_de_vez_recusa_e_encerra() {
    let Some(desktop) = Desktop::start(Script::default()) else {
        return;
    };
    let mut injector = injector(&desktop);
    let stream = desktop.stream();
    injector.button(1, Phase::Down).unwrap();
    stream.remove(Kind::Keyboard);
    stream.remove(Kind::Absolute);
    until("remoção percebida", || injector.monitors().is_empty());
    assert_eq!(
        injector.key(A, Phase::Down, false),
        Err(InjectError::Rejected)
    );
    // Quem encerra ainda pede várias solturas. Se cada uma esperasse, cem não caberiam no prazo.
    let start = Instant::now();
    for _ in 0..100 {
        assert_eq!(injector.button(1, Phase::Up), Err(InjectError::Lost));
    }
    assert!(start.elapsed() < apoio::PATIENCE, "não espera de novo");
    let (did, _) = desktop.did.until(&Did::Gone);
    assert!(did.contains(&Did::Button(BTN_LEFT, false)), "{did:?}");
}

#[test]
fn recepcao_exige_teclado_e_ponteiro() {
    let cases = [
        (
            Script {
                answer: Answer::Refuse,
                ..Script::default()
            },
            DeviceError::Declined,
        ),
        (
            Script {
                answer: Answer::Grant(1),
                ..Script::default()
            },
            DeviceError::Partial,
        ),
        (
            Script {
                answer: Answer::Grant(2),
                ..Script::default()
            },
            DeviceError::Partial,
        ),
        (
            Script {
                kinds: vec![Kind::Pointer, Kind::Absolute],
                ..Script::default()
            },
            DeviceError::Partial,
        ),
        (
            Script {
                eis: false,
                ..Script::default()
            },
            DeviceError::Unsupported,
        ),
        (
            Script {
                broken: true,
                ..Script::default()
            },
            DeviceError::Lost,
        ),
    ];
    for (script, error) in cases {
        let Some(desktop) = Desktop::start(script) else {
            return;
        };
        let injector = desktop.platform().injector(&Cancel::default());
        assert_eq!(injector.err(), Some(error));
        desktop.heard.until(&Heard::Left);
    }
}

#[test]
fn descartar_solta_tudo_e_se_despede() {
    let Some(desktop) = Desktop::start(Script::default()) else {
        return;
    };
    let mut injector = injector(&desktop);
    injector.key(SHIFT, Phase::Down, false).unwrap();
    injector.key(A, Phase::Down, false).unwrap();
    injector.button(1, Phase::Down).unwrap();
    desktop.did.until(&Did::Button(BTN_LEFT, true));
    desktop.did.until(&Did::Frame(Kind::Pointer));
    drop(injector);
    assert_eq!(
        desktop.did.until(&Did::Gone).0,
        [
            Did::Button(BTN_LEFT, false),
            Did::Frame(Kind::Pointer),
            Did::Stop(Kind::Pointer),
            Did::Key(KEY_A, false),
            Did::Key(KEY_LEFTSHIFT, false),
            Did::Frame(Kind::Keyboard),
            Did::Stop(Kind::Keyboard),
            Did::Disconnect,
            Did::Gone,
        ]
    );
    desktop.heard.until(&Heard::Left);
}

#[test]
fn fim_do_outro_lado_interrompe_a_aplicacao() {
    type End = fn(&Desktop, &Stream);
    let ends: [(&str, End); 4] = [
        ("sessão fechada", |d, _| d.close_session()),
        ("portal caiu", |d, _| d.crash()),
        ("fluxo encerrado", |_, s| s.disconnect()),
        ("assento removido", |_, s| s.remove_seat()),
    ];
    for (name, end) in ends {
        let Some(desktop) = Desktop::start(Script::default()) else {
            return;
        };
        let mut injector = injector(&desktop);
        injector.key(A, Phase::Down, false).unwrap();
        desktop.did.until(&Did::Key(KEY_A, true));
        end(&desktop, &desktop.stream());
        desktop.did.until(&Did::Gone);
        if name != "portal caiu" {
            desktop.heard.until(&Heard::Left);
        }
        for key in [A, B] {
            let result = injector.key(key, Phase::Down, false);
            assert_eq!(result, Err(InjectError::Lost), "{name}");
        }
        assert_eq!(
            injector.key(A, Phase::Up, false),
            Err(InjectError::Lost),
            "{name}"
        );
        assert!(desktop.did.rest().is_empty(), "{name}: nada depois do fim");
    }
}

#[test]
fn atalho_global_para_o_controle() {
    let Some(desktop) = Desktop::start(Script::default()) else {
        return;
    };
    let mut watch = desktop.platform().local_watch().unwrap();
    assert_eq!(
        desktop.heard.rest(),
        [Heard::Session, Heard::Shortcut("F8".into())]
    );
    let (sink, seen) = witness();
    watch.start(sink).unwrap();
    // O portal não diz a tecla. Quem recebe não precisa adivinhar: um aperto é uma parada, e soltar
    // não é nada.
    for _ in 0..2 {
        desktop.shortcut(true);
        desktop.shortcut(false);
        assert_eq!(seen.recv_timeout(apoio::PATIENCE), Ok(Local::Stop));
    }
    watch.stop();
    desktop.shortcut(true);
    desktop.shortcut(false);
    // Trocar a tecla nas configurações do sistema não atrapalha.
    desktop.signal(SHORTCUTS, "ShortcutsChanged", |session| {
        (session, shortcut("parar", "Ctrl+Pausa"))
    });
    let (sink, seen_again) = witness();
    watch.start(sink).unwrap();
    desktop.shortcut(true);
    assert_eq!(seen_again.recv_timeout(apoio::PATIENCE), Ok(Local::Stop));
    assert!(
        seen.try_iter().next().is_none(),
        "parada, não conta mais nada"
    );
    drop(watch);
    let (heard, _) = desktop.heard.until(&Heard::Left);
    assert_eq!(heard, [Heard::Closed, Heard::Left]);
}

#[test]
fn sem_atalho_nao_ha_parada_fisica() {
    let cases = [
        (
            Script {
                shortcuts: None,
                ..Script::default()
            },
            DeviceError::Unsupported,
        ),
        // O portal só atende programas instalados, que ele sabe identificar.
        (
            Script {
                offered: 0,
                ..Script::default()
            },
            DeviceError::Unsupported,
        ),
        (
            Script {
                answer: Answer::Refuse,
                ..Script::default()
            },
            DeviceError::Declined,
        ),
        // Depois de uma recusa, o sistema registra o atalho sem tecla.
        (
            Script {
                trigger: "",
                ..Script::default()
            },
            DeviceError::Declined,
        ),
    ];
    for (script, error) in cases {
        let Some(desktop) = Desktop::start(script) else {
            return;
        };
        assert_eq!(desktop.platform().local_watch().err(), Some(error));
    }
}

#[test]
fn perder_o_atalho_encerra_o_controle() {
    type End = fn(&Desktop);
    let ends: [(&str, End); 3] = [
        ("sessão fechada", |d| d.close_session()),
        ("portal caiu", |d| d.crash()),
        ("atalho sem tecla", |d| {
            d.signal(SHORTCUTS, "ShortcutsChanged", |session| {
                (session, shortcut("parar", ""))
            });
        }),
    ];
    for (name, end) in ends {
        let Some(desktop) = Desktop::start(Script::default()) else {
            return;
        };
        let mut watch = desktop.platform().local_watch().unwrap();
        let (sink, seen) = witness();
        watch.start(sink).unwrap();
        end(&desktop);
        assert_eq!(
            seen.recv_timeout(apoio::PATIENCE),
            Ok(Local::SessionChanged),
            "{name}"
        );
        assert_eq!(watch.start(witness().0), Err(DeviceError::Lost), "{name}");
    }
}

#[test]
fn saida_e_rapida() {
    let Some(desktop) = Desktop::start(Script::default()) else {
        return;
    };
    let mut capture = desktop.platform().capture().unwrap();
    let spent = (0..200)
        .map(|_| {
            let (tap, log) = recorder();
            capture.start(CONTROL, tap).unwrap();
            let stream = desktop.armed();
            cross(&desktop, &stream, &log);
            let start = Instant::now();
            stream.key(KEY_F8, true);
            let (_, at) = desktop.heard.until(&Heard::Released(Some(1)));
            desktop.heard.until(&Heard::Left);
            at - start
        })
        .collect();
    let p99 = report(
        "Wayland simulado, da tecla de saída até o portal receber a devolução",
        spent,
    )
    .p99;
    assert!(p99 < Duration::from_millis(50), "{p99:?}");
}

/// O portal só responde por quem controla a borda, então o processo segue o caminho da janela: o
/// ensaio da tecla fica com ela, e a captura espera a pessoa cruzar.
fn session(near: &Desktop, far: &Desktop) -> (Agent, Agent, Stream) {
    let mut stream = None;
    let (a, b) = controlling(
        near.platform(),
        far.platform(),
        |a| {
            a.saw(&Event::Rehearsal(Rehearsal::InWindow));
            a.order(Order::Prove);
        },
        |a| {
            a.saw(&Event::Waiting(Waiting::Capture));
            let armed = near.armed();
            near.tell("Activated", Some(1));
            armed.activate(1);
            // O ponteiro continua andando enquanto o outro computador responde.
            armed.motion(3.0, 0.0);
            stream = Some(armed);
        },
    );
    (a, b, stream.unwrap())
}

/// Dois desktops simulados fazendo o papel de dois computadores, com o processo de verdade em cada
/// um.
#[test]
fn um_computador_controla_o_outro() {
    let (Some(near), Some(far)) = (
        Desktop::start(Script::default()),
        Desktop::start(Script::default()),
    ) else {
        return;
    };
    let (a, b, stream) = session(&near, &far);
    // Tecla morta e a letra que ela acentua: vão as teclas, e quem compõe é o outro computador.
    for code in [KEY_APOSTROPHE, KEY_A] {
        stream.key(code, true);
        stream.key(code, false);
    }
    stream.button(BTN_LEFT, true);
    stream.motion(40.0, 30.0);
    stream.button(BTN_LEFT, false);
    stream.notches(0, 120);
    stream.key(KEY_LEFTSHIFT, true);
    let (did, _) = far.did.until(&Did::Key(KEY_LEFTSHIFT, true));
    let did: Vec<_> = did
        .into_iter()
        .filter(|did| !matches!(did, Did::Frame(_) | Did::Start(..)))
        // O movimento de antes do começo pode ou não ter chegado a tempo de contar.
        .skip_while(|did| !matches!(did, Did::Key(..)))
        .collect();
    assert_eq!(
        did,
        [
            Did::Key(KEY_APOSTROPHE, true),
            Did::Key(KEY_APOSTROPHE, false),
            Did::Key(KEY_A, true),
            Did::Key(KEY_A, false),
            Did::Button(BTN_LEFT, true),
            Did::Motion(40.0, 30.0),
            Did::Button(BTN_LEFT, false),
            Did::Notches(0, 120),
            Did::Key(KEY_LEFTSHIFT, true),
        ]
    );

    stream.key(KEY_F8, true);
    near.heard.until(&Heard::Released(Some(1)));
    let (did, _) = far.did.until(&Did::Gone);
    assert!(did.contains(&Did::Key(KEY_LEFTSHIFT, false)), "{did:?}");
    assert!(
        !did.iter().any(|did| matches!(did, Did::Key(KEY_F8, _))),
        "a tecla de saída não sai deste computador: {did:?}"
    );
    let (end_a, end_b) = (a.ended(), b.ended());
    for (end, by_peer) in [(end_a, false), (end_b, true)] {
        assert_eq!(end.reason, StopReason::ControllerExit);
        assert_eq!((end.by_peer, end.device), (by_peer, None));
        assert_eq!(end.tally.edges, 8);
    }
    assert_eq!((end_b.released, end_b.failed), (1, 0));
    a.exits();
    b.exits();
}

/// Vale para qualquer tecla de saída: a de quem recebe aqui é outra, F9, e o atalho encerra assim mesmo.
#[test]
fn quem_recebe_para_pelo_atalho_global() {
    let (Some(near), Some(far)) = (
        Desktop::start(Script::default()),
        Desktop::start(Script::default()),
    ) else {
        return;
    };
    let (a, b, stream) = session(&near, &far);
    stream.key(KEY_A, true);
    far.did.until(&Did::Key(KEY_A, true));
    far.shortcut(true);
    let (did, _) = far.did.until(&Did::Gone);
    assert!(did.contains(&Did::Key(KEY_A, false)), "{did:?}");
    near.heard.until(&Heard::Released(Some(1)));
    for (end, by_peer) in [(a.ended(), true), (b.ended(), false)] {
        assert_eq!(end.reason, StopReason::ReceiverStop);
        assert_eq!(end.by_peer, by_peer);
    }
    a.exits();
    b.exits();
}

/// O processo é quem diz que a parada ficou com o botão, e diz uma vez só.
#[test]
fn sem_atalho_a_parada_e_pelo_botao() {
    let script = Script {
        shortcuts: None,
        ..Script::default()
    };
    let Some(desktop) = Desktop::start(script) else {
        return;
    };
    let platform = desktop.platform();
    assert_eq!(
        platform.diagnosis().check(Function::Receive).limitations,
        [Limitation::LocalStateUnknown, Limitation::StopByButton]
    );
    let (agent, _packets) = Agent::start(platform);
    agent.order(Order::Open(Opening {
        role: Role::Receiver,
        generation: 1,
        key: F8,
    }));
    assert_eq!(
        agent.prepared(),
        [Limitation::StopByButton, Limitation::LocalStateUnknown]
    );
    agent.order(Order::Stop(StopReason::ReceiverStop));
    assert_eq!(agent.ended().device, None);
    agent.exits();
}

const VICTIM: &str = "KKVM_TESTE_VITIMA";

/// Processo que opera a entrada e nunca termina sozinho. Só roda quando o teste seguinte o chama.
#[test]
#[ignore = "auxiliar do teste de morte do processo"]
fn vitima() {
    let Ok(address) = std::env::var(VICTIM) else {
        return;
    };
    let platform = kkvm_platform_linux::open(Environment {
        session_type: Some("wayland".into()),
        session_bus: Some(address),
        ..Environment::default()
    });
    let mut out = std::io::stdout();
    let mut say = |line: &str| writeln!(out, "{line}").and_then(|()| out.flush()).unwrap();
    let ordered = || std::io::stdin().read_line(&mut String::new()).unwrap();
    let mut capture = platform.capture().unwrap();
    let (tap, log) = recorder();
    capture.start(CONTROL, tap).unwrap();
    log.engaged();
    say("capturando");
    ordered();
    capture.stop();
    ordered();
    let mut injector = platform.injector(&Cancel::default()).unwrap();
    injector.key(A, Phase::Down, false).unwrap();
    say("aplicando");
    std::thread::sleep(Duration::from_secs(60));
}

/// O compositor e o portal percebem a morte pelos soquetes que o sistema fecha, e é isso que faz os
/// dois devolverem a entrada ou soltarem as teclas.
#[test]
fn morte_do_processo_fecha_tudo() {
    let mut spent = Vec::new();
    for applying in [false, true, false, true] {
        let Some(desktop) = Desktop::start(Script::default()) else {
            return;
        };
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "vitima", "--ignored", "--nocapture"])
            .env(VICTIM, &desktop.bus.address)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap())
            .lines()
            .map_while(Result::ok);
        let mut wait = |line: &str| {
            let found = lines.any(|seen| seen.ends_with(line));
            assert!(found, "a vítima não chegou a: {line}");
        };
        let mut orders = child.stdin.take().unwrap();
        let stream = desktop.armed();
        desktop.tell("Activated", Some(1));
        stream.activate(1);
        wait("capturando");
        if applying {
            // A captura termina por inteiro antes de a aplicação começar.
            writeln!(orders).unwrap();
            desktop.did.until(&Did::Gone);
            desktop.heard.until(&Heard::Left);
            writeln!(orders).unwrap();
            wait("aplicando");
            desktop.did.until(&Did::Key(KEY_A, true));
        }
        let start = Instant::now();
        child.kill().unwrap();
        let (did, gone) = desktop.did.until(&Did::Gone);
        assert!(!did.contains(&Did::Disconnect), "ninguém se despediu");
        let (heard, left) = desktop.heard.until(&Heard::Left);
        assert!(!heard.contains(&Heard::Closed), "{heard:?}");
        spent.push(gone.max(left) - start);
        child.wait().unwrap();
    }
    report(
        "Wayland simulado, morte do processo até portal e compositor perceberem",
        spent,
    );
}
