//! O adaptador X11 contra servidores Xvfb de verdade, um por teste.
//!
//! O que faz o papel de teclado e mouse físicos são os dispositivos do próprio Xvfb, acionados por
//! fora do XTEST marcado. Nada aqui toca a sessão de quem roda os testes.

#![cfg(target_os = "linux")]

mod apoio;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use apoio::desktop::Bus;
use apoio::logind::{LEAVING, Logind};
use apoio::x::{
    App, CODE_A, CODE_B, CODE_BACKSPACE, CODE_F8, CODE_SHIFT, Got, HEIGHT, Hands, Saboteur, Server,
    WIDTH,
};
use apoio::{
    A, B, BACKSPACE, F8, Local, PATIENCE, SHIFT, Seen, libraries, recorder, report, until, witness,
};
use kkvm_guard::{Captured, ExitCause, Gate, GateReader, Mode, Rehearsal};
use kkvm_platform::{
    Availability, Backend, Cancel, Capture, CaptureOptions, DeviceError, Function, Held,
    InjectError, Injector, KeyUsage, Limitation, Missing, Phase, Purpose, RepeatOwner, ScrollUnit,
    SessionKind, Tap, TapState, Verdict,
};
use kkvm_platform_linux::detect::Environment;
use tokio::runtime::Runtime;
use x11rb::protocol::randr::{ConnectionExt as _, MonitorInfo};
use x11rb::protocol::xproto::{ConnectionExt as _, GrabStatus, ModMask};

const NEW: Option<bool> = Some(false);
const CONTROL: CaptureOptions = CaptureOptions {
    purpose: Purpose::Control,
    exit_key: F8,
};
const REHEARSAL: CaptureOptions = CaptureOptions {
    purpose: Purpose::Rehearsal,
    exit_key: F8,
};

fn down(key: KeyUsage) -> Seen {
    Seen::Key(key, Phase::Down, NEW)
}

fn up(key: KeyUsage) -> Seen {
    Seen::Key(key, Phase::Up, NEW)
}

fn injector(server: &Server) -> Box<dyn Injector> {
    server.platform().injector(&Cancel::default()).unwrap()
}

/// Captura de controle já ativa, com a guarda de verdade, na ordem em que o processo faz.
fn controlling(server: &Server) -> (Box<dyn Capture>, Arc<Gate>, GateReader) {
    let (gate, mut reader) = Gate::new(F8);
    gate.accept_proof();
    let mut capture = server.platform().capture().unwrap();
    capture.start(CONTROL, gate.clone()).unwrap();
    let mut engaged = false;
    until("captura ativa", || {
        reader.drain(&mut |c| engaged |= c == Captured::Engaged);
        engaged
    });
    assert!(capture.is_neutral());
    assert!(gate.engage());
    (capture, gate, reader)
}

#[test]
fn sessao_x11_e_reconhecida_e_diagnosticada() {
    let Some(server) = Server::start() else {
        return;
    };
    let doctor = server.platform().diagnosis();
    assert_eq!(doctor.session(), SessionKind::X11);
    for function in [Function::Control, Function::Receive] {
        let answer = doctor.check(function);
        assert_eq!(answer.availability, Availability::Granted);
        assert_eq!(answer.backend, Some(Backend::X11));
        assert!(answer.limitations.contains(&Limitation::SharedX11Trust));
        assert_eq!(doctor.request(function), answer);
    }
    assert_eq!(
        doctor.check(Function::ShareScreen).availability,
        Availability::Unavailable(Missing::PortalInterface)
    );
}

/// Quem distribui o programa não precisa exigir nenhuma por causa do adaptador.
#[test]
fn nenhuma_biblioteca_do_sistema_e_carregada() {
    let Some(server) = Server::start() else {
        return;
    };
    let _injector = injector(&server);
    let _controlling = controlling(&server);
    assert_eq!(libraries(), Vec::<String>::new());
}

#[test]
fn wayland_declarado_nao_usa_o_display() {
    let Some(server) = Server::start() else {
        return;
    };
    let platform = kkvm_platform_linux::open(Environment {
        session_type: Some("wayland".into()),
        ..server.environment()
    });
    assert_eq!(platform.diagnosis().session(), SessionKind::Wayland);
}

#[test]
fn sem_sessao_so_diagnostica() {
    let platform = kkvm_platform_linux::open(Environment {
        display: Some(":59000".into()),
        ..Environment::default()
    });
    let doctor = platform.diagnosis();
    assert_eq!(doctor.session(), SessionKind::None);
    for function in [Function::Control, Function::Receive, Function::ShareScreen] {
        let answer = doctor.check(function);
        assert_eq!(
            answer.availability,
            Availability::Unavailable(Missing::GraphicalSession)
        );
        assert!(answer.help.is_some());
    }
    // A rede não depende da sessão. Se um firewall a barra, só o uso mostra.
    let network = doctor.check(Function::Discover);
    assert_eq!(network.availability, Availability::Unverified);
    assert_eq!(network.backend, Some(Backend::Mdns));
    assert!(network.help.unwrap().contains("firewall"));
    assert_eq!(platform.capture().err(), Some(DeviceError::Unsupported));
    assert_eq!(
        platform.injector(&Cancel::default()).err(),
        Some(DeviceError::Unsupported)
    );
    assert_eq!(platform.local_watch().err(), Some(DeviceError::Unsupported));
}

#[test]
fn sem_xtest_so_a_recepcao_fica_indisponivel() {
    let Some(server) = Server::with(&["-extension", "XTEST"]) else {
        return;
    };
    let platform = server.platform();
    let doctor = platform.diagnosis();
    assert_eq!(
        doctor.check(Function::Receive).availability,
        Availability::Unavailable(Missing::X11Extension)
    );
    assert!(doctor.check(Function::Control).availability.is_ready());
    assert_eq!(
        platform.injector(&Cancel::default()).err(),
        Some(DeviceError::Unsupported)
    );
    let (tap, log) = recorder();
    let mut capture = platform.capture().unwrap();
    capture.start(CONTROL, tap).unwrap();
    log.engaged();
}

#[test]
fn ensaio_consome_so_a_tecla_de_saida() {
    let Some(server) = Server::start() else {
        return;
    };
    let (app, hands) = (App::on(&server), Hands::on(&server));
    let (gate, _reader) = Gate::new(F8);
    assert!(gate.rehearse());
    let mut capture = server.platform().capture().unwrap();
    capture.start(REHEARSAL, gate.clone()).unwrap();

    // Uma tecla fabricada não comprova que a tecla física funciona.
    app.client.synthetic_key(CODE_F8, true);
    app.client.synthetic_key(CODE_F8, false);
    hands.tap(CODE_A);
    assert_eq!(
        app.until(Got::Release(CODE_A)),
        [Got::Press(CODE_A), Got::Release(CODE_A)],
        "o resto continua local, e a tecla de saída não chega ao aplicativo"
    );
    assert_eq!(gate.rehearsal(), Rehearsal::Waiting);
    hands.motion(10, 0);
    assert!(app.received().iter().any(|g| matches!(g, Got::Motion(..))));

    hands.press(CODE_F8);
    until("descida ensaiada", || {
        gate.rehearsal() == Rehearsal::Pressed
    });
    hands.release(CODE_F8);
    until("ensaio completo", || gate.rehearsal() == Rehearsal::Proven);
    assert!(app.received().is_empty());
    capture.stop();
    hands.tap(CODE_F8);
    assert_eq!(
        app.until(Got::Release(CODE_F8)),
        [Got::Press(CODE_F8), Got::Release(CODE_F8)],
        "depois do ensaio a tecla volta a ser local"
    );
}

#[test]
fn controle_retem_tudo_e_traduz_para_hid() {
    let Some(server) = Server::start() else {
        return;
    };
    let (app, hands) = (App::on(&server), Hands::on(&server));
    let (tap, log) = recorder();
    let mut capture = server.platform().capture().unwrap();
    capture.start(CONTROL, tap).unwrap();
    log.engaged();
    let before = app.client.pointer();
    app.received();

    hands.press(CODE_SHIFT);
    hands.press(CODE_A);
    hands.release(CODE_A);
    hands.release(CODE_SHIFT);
    // No X11 o 2 é o do meio e o 3 é o direito.
    for button in [1, 2, 3] {
        hands.button(button, true);
        hands.button(button, false);
    }
    hands.motion(7, -3);
    hands.press(CODE_B);
    hands.release(CODE_B);
    assert_eq!(
        log.until(up(B)),
        [
            down(SHIFT),
            down(A),
            up(A),
            up(SHIFT),
            Seen::Button(1, Phase::Down),
            Seen::Button(1, Phase::Up),
            Seen::Button(3, Phase::Down),
            Seen::Button(3, Phase::Up),
            Seen::Button(2, Phase::Down),
            Seen::Button(2, Phase::Up),
            Seen::Motion(7 * 256, -3 * 256),
            down(B),
            up(B),
        ]
    );
    assert!(app.received().is_empty(), "o aplicativo daqui não vê nada");
    assert_eq!(app.client.pointer(), before, "o ponteiro local fica parado");
    assert_eq!(app.client.try_keyboard(), GrabStatus::ALREADY_GRABBED);
    assert_eq!(app.client.try_pointer(), GrabStatus::ALREADY_GRABBED);

    capture.release();
    until("uso local", || {
        app.client.try_keyboard() == GrabStatus::SUCCESS
    });
    app.client.assert_free();
    hands.motion(5, 5);
    until("ponteiro local", || app.client.pointer() != before);
    capture.release();
    capture.stop();
    capture.stop();
}

#[test]
fn movimento_continua_na_borda() {
    let Some(server) = Server::start() else {
        return;
    };
    let (app, hands) = (App::on(&server), Hands::on(&server));
    hands.motion(WIDTH * 2, 0);
    until("canto", || app.client.pointer().0 == WIDTH - 1);
    let (tap, log) = recorder();
    let mut capture = server.platform().capture().unwrap();
    capture.start(CONTROL, tap).unwrap();
    log.engaged();
    for _ in 0..200 {
        hands.motion(25, 0);
    }
    hands.tap(CODE_A);
    let moved: i32 = log
        .until(up(A))
        .iter()
        .filter_map(|seen| match seen {
            Seen::Motion(dx, _) => Some(dx),
            _ => None,
        })
        .sum();
    assert_eq!(moved, 200 * 25 * 256);
    assert_eq!(app.client.pointer().0, WIDTH - 1);
}

#[test]
fn repeticao_automatica_nao_vira_transicao() {
    let Some(server) = Server::repeating() else {
        return;
    };
    let (app, hands) = (App::on(&server), Hands::on(&server));
    // Neste servidor a repetição existe: o aplicativo recebe solturas e descidas coladas.
    hands.press(CODE_A);
    until("repetição no aplicativo", || {
        app.received().contains(&Got::Release(CODE_A))
    });
    hands.release(CODE_A);

    let (tap, log) = recorder();
    let mut capture = server.platform().capture().unwrap();
    capture.start(CONTROL, tap).unwrap();
    log.engaged();
    hands.press(CODE_A);
    std::thread::sleep(Duration::from_millis(400));
    hands.release(CODE_A);
    assert_eq!(log.until(up(A)), [down(A), up(A)]);
}

#[test]
fn saida_fisica_devolve_o_uso_local_sem_vazar_a_tecla() {
    let Some(server) = Server::start() else {
        return;
    };
    let (app, hands) = (App::on(&server), Hands::on(&server));
    let (mut capture, gate, mut reader) = controlling(&server);
    app.received();
    hands.press(CODE_SHIFT);
    hands.press(CODE_F8);
    until("saída", || gate.mode() == Mode::Tail);
    assert_eq!(gate.exit_cause(), Some(ExitCause::ExitKey));
    // Ninguém chamou `release`: a própria captura devolveu, com a tecla ainda mantida.
    until("teclado livre", || {
        app.client.try_keyboard() == GrabStatus::SUCCESS
    });
    app.client.assert_free();
    hands.release(CODE_F8);
    hands.release(CODE_SHIFT);
    until("fim da cauda", || gate.tail_finished());
    assert!(
        !app.received().contains(&Got::Press(CODE_F8)),
        "a tecla de saída não age aqui"
    );
    // Antes mesmo de desinstalar, a próxima pressão já é uso local.
    until("tecla de saída liberada", || {
        hands.tap(CODE_F8);
        app.received().contains(&Got::Press(CODE_F8))
    });
    capture.stop();
    let mut sent = Vec::new();
    reader.drain(&mut |c| sent.push(c));
    assert!(sent.is_empty(), "nada é enviado depois da saída: {sent:?}");
}

/// Mantida, a tecla de saída repete no servidor, e cada repetição prende o teclado de novo.
#[test]
fn saida_mantida_so_custa_a_primeira_outra_tecla() {
    let Some(server) = Server::repeating() else {
        return;
    };
    let (app, hands) = (App::on(&server), Hands::on(&server));
    let (_capture, gate, _reader) = controlling(&server);
    app.received();
    hands.press(CODE_F8);
    until("saída", || gate.mode() == Mode::Tail);
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        !app.received().contains(&Got::Press(CODE_F8)),
        "a repetição da tecla de saída não pode agir aqui"
    );
    // Outra tecla interrompe a repetição, e a captura, ao recebê-la, solta o teclado.
    hands.tap(CODE_B);
    until("teclado livre", || {
        app.client.try_keyboard() == GrabStatus::SUCCESS
    });
    app.client.ungrab();
    app.received();
    hands.tap(CODE_A);
    let got = app.until(Got::Release(CODE_A));
    assert_eq!(got[0], Got::Press(CODE_A), "a segunda já é local");
    hands.release(CODE_F8);
    until("fim da cauda", || gate.tail_finished());
}

/// A pessoa segura uma tecla, e o controle acaba por outro motivo. O servidor continua a repeti-la,
/// agora para a janela em foco, que nunca a viu descer.
#[test]
fn tecla_mantida_no_fim_nao_repete_aqui() {
    let Some(server) = Server::repeating() else {
        return;
    };
    let (app, hands) = (App::on(&server), Hands::on(&server));
    // Um atalho de outro programa com a mesma tecla não desfaz a proteção.
    let other = server.client();
    other.shortcut(ModMask::CONTROL, CODE_BACKSPACE);
    let (mut capture, gate, mut reader) = controlling(&server);
    app.received();
    hands.press(CODE_BACKSPACE);
    until("tecla enviada", || {
        let mut sent = 0;
        reader.drain(&mut |_| sent += 1);
        sent > 0
    });
    // O outro computador encerra, na ordem em que o processo faz.
    assert!(gate.disengage(ExitCause::Requested));
    capture.release();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(app.received(), [], "o aplicativo não vê nenhuma repetição");
    // Outra tecla interrompe a repetição e só ela se perde. O uso local já voltou.
    hands.tap(CODE_B);
    until("teclado livre", || {
        other.try_keyboard() == GrabStatus::SUCCESS
    });
    other.ungrab();
    app.received();
    hands.tap(CODE_B);
    assert_eq!(app.until(Got::Release(CODE_B))[0], Got::Press(CODE_B));

    hands.release(CODE_BACKSPACE);
    until("fim da cauda", || gate.tail_finished());
    until("tecla local de novo", || {
        hands.tap(CODE_BACKSPACE);
        app.received().contains(&Got::Press(CODE_BACKSPACE))
    });
    capture.stop();
}

/// A tecla desce com o teclado ainda preso, e a devolução vem de outra thread antes de a captura
/// notar.
#[test]
fn tecla_apertada_no_instante_do_fim_nao_repete_aqui() {
    let Some(server) = Server::repeating() else {
        return;
    };
    let (app, hands) = (App::on(&server), Hands::on(&server));
    let (tap, log) = recorder();
    let mut capture = server.platform().capture().unwrap();
    capture.start(CONTROL, tap.clone()).unwrap();
    log.engaged();
    let busy = tap.busy();
    hands.button(1, true);
    log.until(Seen::Button(1, Phase::Down));
    hands.button(1, false);
    hands.press(CODE_BACKSPACE);
    capture.release();
    drop(busy);
    app.assert_quiet(CODE_BACKSPACE);
    hands.release(CODE_BACKSPACE);
    until("tecla local de novo", || {
        hands.tap(CODE_BACKSPACE);
        app.received().contains(&Got::Press(CODE_BACKSPACE))
    });
}

#[test]
fn tecla_mantida_quando_a_captura_cai_para_de_repetir() {
    let Some(server) = Server::repeating() else {
        return;
    };
    let (app, hands) = (App::on(&server), Hands::on(&server));
    let (tap, log) = recorder();
    let mut capture = server.platform().capture().unwrap();
    capture.start(CONTROL, tap).unwrap();
    log.engaged();
    hands.press(CODE_BACKSPACE);
    log.until(down(BACKSPACE));
    hide_capture(&server);
    assert_eq!(log.lost(), DeviceError::Lost);
    app.assert_quiet(CODE_BACKSPACE);
    // A soltura ainda chega: é por ela que o processo sabe que a cauda acabou.
    hands.release(CODE_BACKSPACE);
    assert_eq!(log.until(up(BACKSPACE)), [up(BACKSPACE)]);
    capture.stop();
    assert!(log.rest().is_empty(), "nada retoma sozinho");
}

/// Um teclado e um mouse no mesmo cabo saem juntos. Quando a soltura é lida, o teclado já não existe
/// para o servidor.
#[test]
fn soltura_de_um_teclado_desligado_ainda_chega() {
    let Some(server) = Server::start() else {
        return;
    };
    let hands = Hands::on(&server);
    let (tap, log) = recorder();
    let mut capture = server.platform().capture().unwrap();
    capture.start(CONTROL, tap.clone()).unwrap();
    log.engaged();
    let busy = tap.busy();
    hands.press(CODE_A);
    log.until(down(A));
    hands.button(1, true);
    hands.unplug();
    drop(busy);
    let button = |phase| Seen::Button(1, phase);
    assert_eq!(
        log.until(up(A)),
        [button(Phase::Down), button(Phase::Up), up(A)]
    );
}

/// O servidor desfaz só o grab do ponteiro quando a nossa janela fica fora da tela.
#[test]
fn tela_que_muda_de_tamanho_encerra() {
    let Some(server) = Server::start() else {
        return;
    };
    let (other, hands) = (server.client(), Hands::on(&server));
    hands.motion(WIDTH, HEIGHT);
    until("canto", || other.pointer() == (WIDTH - 1, HEIGHT - 1));
    let mut capture = server.platform().capture().unwrap();
    for (width, height) in [(WIDTH / 2, HEIGHT / 2), (WIDTH, HEIGHT)] {
        let (tap, log) = recorder();
        capture.start(CONTROL, tap).unwrap();
        log.engaged();
        if !server.resize(width, height) {
            return;
        }
        assert_eq!(log.lost(), DeviceError::Lost, "{width}x{height}");
        server.client().assert_free();
    }
}

#[test]
fn saida_por_tecla_fabricada_nao_tranca_ninguem() {
    let Some(server) = Server::start() else {
        return;
    };
    let app = App::on(&server);
    let (_capture, gate, _reader) = controlling(&server);
    // Movimento e teclas fabricadas não são captura.
    app.client.synthetic_move(40, 0);
    app.client.synthetic_key(CODE_A, true);
    app.client.synthetic_key(CODE_A, false);
    assert_eq!(gate.mode(), Mode::Active);
    app.client.synthetic_key(CODE_F8, true);
    until("saída", || gate.exit_cause() == Some(ExitCause::ExitKey));
    app.client.synthetic_key(CODE_F8, false);
    until("nenhuma cauda à espera", || gate.tail_finished());
    until("teclado livre", || {
        app.client.try_keyboard() == GrabStatus::SUCCESS
    });
}

#[test]
fn entrada_fabricada_nao_e_capturada() {
    let Some(server) = Server::start() else {
        return;
    };
    let (app, hands) = (App::on(&server), Hands::on(&server));
    let (tap, log) = recorder();
    let mut capture = server.platform().capture().unwrap();
    capture.start(CONTROL, tap).unwrap();
    log.engaged();
    for _ in 0..20 {
        app.client.synthetic_move(3, 3);
        app.client.synthetic_key(CODE_A, true);
        app.client.synthetic_key(CODE_A, false);
    }
    hands.tap(CODE_B);
    assert_eq!(log.until(up(B)), [down(B), up(B)]);
}

/// O processo só passa a consumir depois que o outro computador responde, e a pessoa não para o
/// mouse para esperar.
#[test]
fn entrada_durante_a_espera_nao_encerra_e_a_saida_ja_vale() {
    let Some(server) = Server::start() else {
        return;
    };
    let (other, hands) = (server.client(), Hands::on(&server));
    for leaving in [false, true] {
        let (tap, log) = recorder();
        tap.refuse(true);
        let mut capture = server.platform().capture().unwrap();
        capture.start(CONTROL, tap.clone()).unwrap();
        log.engaged();
        hands.motion(5, 5);
        hands.button(1, true);
        hands.button(1, false);
        hands.tap(CODE_A);
        log.until(up(A));
        assert_eq!(other.try_keyboard(), GrabStatus::ALREADY_GRABBED);
        if leaving {
            hands.tap(CODE_F8);
            assert_eq!(
                log.until(up(F8)),
                [down(F8), Seen::State(TapState::Disengaged), up(F8)]
            );
        } else {
            tap.refuse(false);
            hands.tap(CODE_A);
            log.until(up(A));
            assert_eq!(other.try_keyboard(), GrabStatus::ALREADY_GRABBED);
            // Quem consumia e parou de consumir não quer mais a entrada.
            tap.refuse(true);
            hands.motion(1, 0);
            log.until(Seen::State(TapState::Disengaged));
        }
        server.client().assert_free();
    }
}

#[test]
fn desistencia_da_guarda_devolve_o_uso_local() {
    let Some(server) = Server::start() else {
        return;
    };
    let (app, hands) = (App::on(&server), Hands::on(&server));
    let (_capture, gate, mut reader) = controlling(&server);
    hands.tap(CODE_A);
    let mut keys = 0;
    until("teclas consumidas", || {
        reader.drain(&mut |c| keys += u32::from(matches!(c, Captured::Key { .. })));
        keys == 2
    });
    // Outra parte do programa encerra, e ninguém chega a chamar `release`.
    assert!(gate.disengage(ExitCause::Supervision));
    hands.motion(1, 0);
    until("teclado livre", || {
        app.client.try_keyboard() == GrabStatus::SUCCESS
    });
    app.client.assert_free();
}

#[test]
fn outro_programa_com_o_teclado_ou_o_ponteiro_impede_e_nada_sobra() {
    let Some(server) = Server::start() else {
        return;
    };
    let (other, third) = (server.client(), server.client());
    let platform = server.platform();
    let (tap, log) = recorder();
    let mut capture = platform.capture().unwrap();

    assert_eq!(other.try_keyboard(), GrabStatus::SUCCESS);
    assert_eq!(capture.start(CONTROL, tap.clone()), Err(DeviceError::Busy));
    assert_eq!(
        third.try_pointer(),
        GrabStatus::SUCCESS,
        "o ponteiro obtido foi devolvido"
    );
    other.ungrab();
    third.ungrab();

    assert_eq!(other.try_pointer(), GrabStatus::SUCCESS);
    assert_eq!(capture.start(CONTROL, tap.clone()), Err(DeviceError::Busy));
    assert_eq!(
        third.try_keyboard(),
        GrabStatus::SUCCESS,
        "o teclado obtido foi devolvido"
    );
    other.ungrab();
    third.ungrab();
    assert!(log.rest().is_empty(), "nunca esteve ativa");

    capture.start(CONTROL, tap).unwrap();
    log.engaged();
}

#[test]
fn tecla_de_saida_de_outro_programa_e_recusada() {
    let Some(server) = Server::start() else {
        return;
    };
    let other = server.client();
    let (tap, log) = recorder();
    let mut capture = server.platform().capture().unwrap();
    // Um atalho com modificador, comum em desktops, não atrapalha.
    other.shortcut(ModMask::CONTROL, CODE_F8);
    capture.start(REHEARSAL, tap.clone()).unwrap();
    log.engaged();
    capture.stop();
    other.shortcut(ModMask::from(0u16), CODE_F8);
    assert_eq!(
        capture.start(REHEARSAL, tap.clone()),
        Err(DeviceError::Busy)
    );
    assert_eq!(capture.start(CONTROL, tap), Err(DeviceError::Busy));
    server.client().assert_free();
}

/// Esconde a janela que prende a entrada, o que também desfaz os grabs dela.
fn hide_capture(server: &Server) {
    let other = server.client();
    let windows = other.windows();
    let (window, _) = windows.iter().find(|(_, width)| *width == 1).unwrap();
    other.conn.unmap_window(*window).unwrap().check().unwrap();
}

#[test]
fn janela_escondida_por_outro_programa_encerra() {
    let Some(server) = Server::start() else {
        return;
    };
    let (tap, log) = recorder();
    let mut capture = server.platform().capture().unwrap();
    capture.start(CONTROL, tap).unwrap();
    log.engaged();
    hide_capture(&server);
    assert_eq!(log.lost(), DeviceError::Lost);
    server.client().assert_free();
    capture.release();
    capture.stop();
    assert!(log.rest().is_empty(), "nada retoma sozinho");
}

#[test]
fn queda_do_servidor_encerra_sem_prender_ninguem() {
    let Some(mut server) = Server::start() else {
        return;
    };
    let platform = server.platform();
    let (tap, log) = recorder();
    let mut capture = platform.capture().unwrap();
    capture.start(CONTROL, tap).unwrap();
    log.engaged();
    let mut injector = injector(&server);
    injector.key(A, Phase::Down, false).unwrap();
    let mut watch = platform.local_watch().unwrap();
    let (sink, seen) = witness();
    watch.start(sink).unwrap();

    server.kill();
    assert_eq!(log.lost(), DeviceError::Lost);
    assert_eq!(seen.recv_timeout(PATIENCE), Ok(Local::SessionChanged));
    until("injeção perdida", || {
        injector.key(B, Phase::Down, false) == Err(InjectError::Lost)
    });
    assert_eq!(injector.held_locally(A), None);
    assert!(injector.monitors().is_empty());
    assert!(!capture.is_neutral(), "sem resposta não começa nada");
    capture.release();
    capture.stop();
    watch.stop();
    drop(injector);
}

/// Captura e observação em curso, até `end` tirar a sessão da pessoa. O servidor X11 é de verdade, e
/// o logind é simulado. Uma tecla fica mantida o tempo todo.
fn session_ends(name: &str, held: u8, end: impl FnOnce(&Runtime, &Logind, &mut Bus)) {
    let (Some(server), Some(mut bus)) = (Server::repeating(), Bus::start()) else {
        return;
    };
    let runtime = Runtime::new().unwrap();
    let logind = Logind::start(&runtime, &bus.address, true, false);
    let platform = kkvm_platform_linux::open(Environment {
        system_bus: Some(bus.address.clone()),
        ..server.environment()
    });
    let (tap, log) = recorder();
    let mut capture = platform.capture().unwrap();
    capture.start(CONTROL, tap).unwrap();
    log.engaged();
    logind.watched();
    let mut watch = platform.local_watch().unwrap();
    let (sink, seen) = witness();
    watch.start(sink).unwrap();
    logind.watched();
    let hands = Hands::on(&server);
    hands.press(held);
    assert!(matches!(
        seen.recv_timeout(PATIENCE),
        Ok(Local::Key(_, Phase::Down))
    ));
    log.until(match held {
        CODE_F8 => Seen::State(TapState::Disengaged),
        _ => down(A),
    });
    // Tempo para a repetição começar.
    std::thread::sleep(Duration::from_millis(100));

    end(&runtime, &logind, &mut bus);
    assert_eq!(log.lost(), DeviceError::SessionChanged, "{name}");
    // Quem vai desbloquear a tela já tem o teclado quando o aviso chega.
    server.client().assert_free();
    assert_eq!(seen.recv_timeout(PATIENCE), Ok(Local::SessionChanged));
    capture.stop();
    watch.stop();
    assert!(log.rest().is_empty() && seen.try_iter().next().is_none());
}

#[test]
fn bloqueio_troca_e_suspensao_devolvem_o_teclado_e_encerram() {
    for event in LEAVING {
        session_ends(&format!("{event:?}"), CODE_A, |runtime, logind, _| {
            logind.emit(runtime, event);
        });
    }
}

/// Mantida, a tecla de saída continua reservada, e cada repetição prenderia o teclado de novo.
#[test]
fn bloqueio_logo_depois_da_saida_tambem_devolve_o_teclado() {
    session_ends("bloqueio", CODE_F8, |runtime, logind, _| {
        logind.emit(runtime, LEAVING[0]);
    });
}

/// Sem ele, ninguém mais avisaria de um bloqueio.
#[test]
fn queda_do_barramento_do_sistema_encerra() {
    session_ends("queda", CODE_A, |_, _, bus| bus.kill());
}

#[test]
fn com_a_sessao_ja_bloqueada_o_teclado_volta_logo() {
    let (Some(server), Some(bus)) = (Server::start(), Bus::start()) else {
        return;
    };
    let runtime = Runtime::new().unwrap();
    let _logind = Logind::start(&runtime, &bus.address, true, true);
    let platform = kkvm_platform_linux::open(Environment {
        system_bus: Some(bus.address.clone()),
        ..server.environment()
    });
    let (tap, log) = recorder();
    let mut capture = platform.capture().unwrap();
    capture.start(CONTROL, tap).unwrap();
    assert_eq!(log.lost(), DeviceError::SessionChanged);
    server.client().assert_free();
}

#[test]
fn neutro_so_considera_o_que_e_fisico() {
    let Some(server) = Server::start() else {
        return;
    };
    let (other, hands) = (server.client(), Hands::on(&server));
    let mut capture = server.platform().capture().unwrap();
    assert!(capture.is_neutral());
    other.synthetic_key(CODE_A, true);
    assert!(capture.is_neutral(), "tecla fabricada não é a pessoa");
    other.synthetic_key(CODE_A, false);
    hands.press(CODE_B);
    assert!(!capture.is_neutral());
    hands.release(CODE_B);
    assert!(capture.is_neutral());
    hands.button(1, true);
    assert!(!capture.is_neutral());
    hands.button(1, false);
    assert!(capture.is_neutral());
}

#[test]
fn aplica_teclas_botoes_e_rolagem_no_aplicativo() {
    let Some(server) = Server::start() else {
        return;
    };
    let app = App::on(&server);
    let mut injector = injector(&server);
    assert_eq!(injector.repeat(), RepeatOwner::System);
    injector.key(SHIFT, Phase::Down, false).unwrap();
    injector.key(A, Phase::Down, false).unwrap();
    injector.key(A, Phase::Up, false).unwrap();
    injector.key(SHIFT, Phase::Up, false).unwrap();
    // HID: 2 é o direito e 3 é o do meio.
    for button in [1, 2, 3, 4, 5] {
        injector.button(button, Phase::Down).unwrap();
        injector.button(button, Phase::Up).unwrap();
    }
    injector.flush().unwrap();
    let clicks = |code| [Got::ButtonPress(code), Got::ButtonRelease(code)];
    let mut expected = vec![
        Got::Press(CODE_SHIFT),
        Got::Press(CODE_A),
        Got::Release(CODE_A),
        Got::Release(CODE_SHIFT),
    ];
    for code in [1, 3, 2, 8, 9] {
        expected.extend(clicks(code));
    }
    assert_eq!(app.until(Got::ButtonRelease(9)), expected);

    // Fração acumulada: três quartos de entalhe não rolam, e o seguinte completa um.
    let notch = ScrollUnit::Notch120;
    injector.scroll(0, 90, notch).unwrap();
    injector.scroll(0, 30, notch).unwrap();
    injector.scroll(0, -240, notch).unwrap();
    injector.scroll(120, 0, notch).unwrap();
    injector.scroll(-120, 0, notch).unwrap();
    injector.scroll(0, 25 * 256, ScrollUnit::Subpixel).unwrap();
    injector.scroll(0, 25 * 256, ScrollUnit::Subpixel).unwrap();
    injector.flush().unwrap();
    let expected: Vec<_> = [4, 5, 5, 7, 6, 4].into_iter().flat_map(clicks).collect();
    assert_eq!(app.until(Got::ButtonRelease(4)).len(), 2);
    assert_eq!(app.until(Got::ButtonRelease(4)), expected[2..]);

    assert_eq!(
        injector.key(KeyUsage::keyboard(0xFF), Phase::Down, false),
        Err(InjectError::Unmapped)
    );
    assert_eq!(injector.button(12, Phase::Down), Err(InjectError::Unmapped));
    injector.flush().unwrap();
}

#[test]
fn sistema_repete_a_tecla_aplicada() {
    let Some(server) = Server::repeating() else {
        return;
    };
    let app = App::on(&server);
    let mut injector = injector(&server);
    injector.key(A, Phase::Down, false).unwrap();
    let mut presses = 0;
    until("repetição", || {
        let got = app.received();
        presses += got.iter().filter(|g| **g == Got::Press(CODE_A)).count();
        presses >= 5
    });
    injector.key(A, Phase::Up, false).unwrap();
}

#[test]
fn move_o_ponteiro_com_fracao_e_por_monitor() {
    let Some(server) = Server::start() else {
        return;
    };
    let other = server.client();
    let mut injector = injector(&server);
    let whole = injector.monitors();
    assert_eq!(whole.len(), 1);
    assert_eq!(
        (whole[0].width as i32, whole[0].height as i32),
        (WIDTH, HEIGHT)
    );
    injector.move_to(0, 0, 0).unwrap();
    until("canto", || other.pointer() == (0, 0));
    for _ in 0..256 {
        injector.move_by(100, 25).unwrap();
    }
    until("fração acumulada", || other.pointer() == (100, 25));
    // Um total enorme custa um pedido, e o que ele não anda é esquecido.
    other.watch_motion();
    injector.move_by(-1_000_000 * 256, 40_000 * 256).unwrap();
    until("deslocamento enorme", || other.pointer() == (0, HEIGHT - 1));
    assert_eq!(other.motions(), 1);
    injector.move_by(i64::MAX - 255, i64::MIN).unwrap();
    until("deslocamento máximo", || other.pointer() == (WIDTH - 1, 0));
    assert_eq!(other.motions(), 1);
    injector.move_by(-256, 256).unwrap();
    until("um pixel", || other.pointer() == (WIDTH - 2, 1));

    // Dois monitores declarados sobre a mesma tela, o principal à direita.
    let name = |text: &[u8]| {
        let atom = other.conn.intern_atom(false, text).unwrap();
        atom.reply().unwrap().atom
    };
    let half = WIDTH as u16 / 2;
    let output = {
        let resources = other.conn.randr_get_screen_resources_current(other.root);
        resources.unwrap().reply().unwrap().outputs[0]
    };
    for (text, x, primary, outputs) in [
        (&b"direito"[..], half as i16, true, vec![output]),
        (&b"esquerdo"[..], 0, false, vec![]),
    ] {
        let info = MonitorInfo {
            name: name(text),
            primary,
            automatic: false,
            x,
            y: 0,
            width: half,
            height: HEIGHT as u16,
            width_in_millimeters: 300,
            height_in_millimeters: 200,
            outputs,
        };
        let asked = other.conn.randr_set_monitor(other.root, info);
        asked.unwrap().check().unwrap();
    }
    let monitors = injector.monitors();
    assert_eq!(
        monitors
            .iter()
            .map(|m| (m.index, m.x, m.primary))
            .collect::<Vec<_>>(),
        [(0, i32::from(half), true), (1, 0, false)]
    );
    injector.move_to(0, 0, u32::MAX).unwrap();
    until("início do principal", || {
        other.pointer() == (WIDTH / 2, HEIGHT - 1)
    });
    injector.move_to(1, u32::MAX, 0).unwrap();
    until("fim do secundário", || {
        other.pointer() == (WIDTH / 2 - 1, 0)
    });
    assert_eq!(injector.move_to(2, 0, 0), Err(InjectError::Rejected));
}

#[test]
fn tecla_fisica_e_aplicada_nao_se_confundem() {
    let Some(server) = Server::start() else {
        return;
    };
    let (other, hands) = (server.client(), Hands::on(&server));
    let mut injector = injector(&server);
    assert_eq!(injector.held_locally(A), Some(false));
    injector.key(A, Phase::Down, false).unwrap();
    assert_eq!(
        injector.held_locally(A),
        Some(false),
        "é nossa, não da pessoa"
    );
    hands.press(CODE_A);
    assert_eq!(injector.held_locally(A), Some(true));
    // Aqui uma soltura do XTEST soltaria a tecla da pessoa. Encerrar não faz isso.
    drop(injector);
    assert!(other.key_down(CODE_A), "a tecla da pessoa continua");
    hands.release(CODE_A);
    assert!(!other.key_down(CODE_A), "não pode sobrar tecla presa");
}

/// O XTEST continua achando que segura uma tecla que não pôde ser solta. A execução seguinte
/// precisa conseguir pressioná-la mesmo assim.
#[test]
fn modificador_deixado_por_outra_execucao_volta_a_funcionar() {
    let Some(server) = Server::start() else {
        return;
    };
    let (app, hands) = (App::on(&server), Hands::on(&server));
    let mut first = injector(&server);
    first.key(SHIFT, Phase::Down, false).unwrap();
    first.flush().unwrap();
    hands.press(CODE_SHIFT);
    drop(first);
    hands.release(CODE_SHIFT);
    assert!(!app.client.key_down(CODE_SHIFT));
    app.received();

    let mut second = injector(&server);
    second.key(SHIFT, Phase::Down, false).unwrap();
    app.until(Got::Press(CODE_SHIFT));
    assert!(app.client.key_down(CODE_SHIFT));
    second.key(SHIFT, Phase::Up, false).unwrap();
    app.until(Got::Release(CODE_SHIFT));
    assert!(!app.client.key_down(CODE_SHIFT));
}

/// Com o botão também é assim: sem soltar o antigo, o primeiro clique se perderia.
#[test]
fn botao_deixado_por_outra_execucao_volta_a_clicar() {
    let Some(server) = Server::start() else {
        return;
    };
    let app = App::on(&server);
    app.client.synthetic_button(1, true);
    app.received();
    let mut injector = injector(&server);
    for _ in 0..2 {
        injector.button(1, Phase::Down).unwrap();
        injector.button(1, Phase::Up).unwrap();
    }
    let (down, up) = (Got::ButtonPress(1), Got::ButtonRelease(1));
    assert_eq!(app.received(), [up, down, up, down, up]);
}

/// Quem chama esquece a tecla assim que a soltura dá certo. A recusa precisa aparecer nela, e não
/// em uma chamada seguinte, quando ninguém mais tentaria soltar.
#[test]
fn soltura_recusada_e_avisada_na_hora() {
    let Some(server) = Server::start() else {
        return;
    };
    let (other, saboteur) = (server.client(), Saboteur::before(&server));
    let mut injector = saboteur.platform().injector(&Cancel::default()).unwrap();
    let all = [Held::Key(SHIFT), Held::Key(A), Held::Button(1)];
    for held in all {
        injector.hold(held, Phase::Down).unwrap();
    }
    saboteur.sabotage(true);
    for held in all {
        assert_eq!(injector.hold(held, Phase::Up), Err(InjectError::Rejected));
    }
    assert_eq!(saboteur.refused(), 3);
    assert!(other.key_down(CODE_SHIFT) && other.key_down(CODE_A));
    assert_eq!(other.buttons(), 1);
    saboteur.sabotage(false);
    injector.key(A, Phase::Up, false).unwrap();
    assert!(!other.key_down(CODE_A), "aceita é o mesmo que solta");
    injector.flush().unwrap();
    // O que foi recusado e não se tentou de novo ainda é dele, e sai no fim.
    drop(injector);
    assert!(!other.key_down(CODE_SHIFT));
    assert_eq!(other.buttons(), 0);
}

#[test]
fn descartar_solta_so_o_que_foi_aplicado() {
    let Some(server) = Server::start() else {
        return;
    };
    let (other, hands) = (server.client(), Hands::on(&server));
    let mut injector = injector(&server);
    injector.key(SHIFT, Phase::Down, false).unwrap();
    injector.key(A, Phase::Down, false).unwrap();
    injector.button(1, Phase::Down).unwrap();
    injector.flush().unwrap();
    hands.press(CODE_B);
    until("tudo pressionado", || {
        other.key_down(CODE_A) && other.key_down(CODE_SHIFT) && other.buttons() == 1
    });
    drop(injector);
    assert!(!other.key_down(CODE_A) && !other.key_down(CODE_SHIFT));
    assert_eq!(other.buttons(), 0);
    assert!(other.key_down(CODE_B), "a tecla da pessoa continua");
}

#[test]
fn observacao_local_ve_so_o_teclado_fisico() {
    let Some(server) = Server::repeating() else {
        return;
    };
    let (other, hands) = (server.client(), Hands::on(&server));
    let mut injector = injector(&server);
    let mut watch = server.platform().local_watch().unwrap();
    let (sink, seen) = witness();
    watch.start(sink).unwrap();
    injector.key(A, Phase::Down, false).unwrap();
    injector.key(A, Phase::Up, false).unwrap();
    other.synthetic_key(CODE_SHIFT, true);
    other.synthetic_key(CODE_SHIFT, false);
    hands.press(CODE_F8);
    std::thread::sleep(Duration::from_millis(200));
    hands.release(CODE_F8);
    assert_eq!(seen.recv_timeout(PATIENCE), Ok(Local::Key(F8, Phase::Down)));
    assert_eq!(
        seen.recv_timeout(PATIENCE),
        Ok(Local::Key(F8, Phase::Up)),
        "a repetição não é uma nova pressão"
    );
    watch.stop();
    watch.stop();
    hands.tap(CODE_F8);
    assert_eq!(seen.try_iter().count(), 0, "parado não observa");
}

#[test]
fn observacao_continua_com_o_teclado_preso_por_outro_programa() {
    let Some(server) = Server::start() else {
        return;
    };
    let (other, hands) = (server.client(), Hands::on(&server));
    let mut watch = server.platform().local_watch().unwrap();
    let (sink, seen) = witness();
    watch.start(sink).unwrap();
    assert_eq!(other.try_keyboard(), GrabStatus::SUCCESS);
    hands.tap(CODE_F8);
    assert_eq!(seen.recv_timeout(PATIENCE), Ok(Local::Key(F8, Phase::Down)));
}

/// Da pressão física da tecla de saída até outro programa conseguir o teclado, sozinha e com outras
/// mantidas, que são reservadas antes.
#[test]
fn saida_e_rapida() {
    let Some(server) = Server::start() else {
        return;
    };
    let (other, hands) = (server.client(), Hands::on(&server));
    // Os atalhos de um desktop, que o servidor confere a cada reserva.
    for code in 100..=200 {
        for modifiers in [0x04u16, 0x08, 0x0C, 0x40, 0x41] {
            other.shortcut(modifiers.into(), code);
        }
    }
    let alone = "X11, saída física até o teclado livre";
    let along = "X11, o mesmo com três teclas mantidas";
    for (what, held) in [
        (alone, &[][..]),
        (along, &[CODE_SHIFT, CODE_A, CODE_BACKSPACE]),
    ] {
        let mut spent = Vec::new();
        for _ in 0..200 {
            let (mut capture, gate, mut reader) = controlling(&server);
            held.iter().for_each(|code| hands.press(*code));
            let mut sent = 0;
            until("teclas mantidas", || {
                reader.drain(&mut |_| sent += 1);
                sent == held.len()
            });
            let start = Instant::now();
            hands.press(CODE_F8);
            until("teclado livre", || {
                other.try_keyboard() == GrabStatus::SUCCESS
            });
            spent.push(start.elapsed());
            other.ungrab();
            hands.release(CODE_F8);
            held.iter().for_each(|code| hands.release(*code));
            until("fim da cauda", || gate.tail_finished());
            capture.stop();
        }
        let p99 = report(what, spent).p99;
        assert!(p99 < Duration::from_millis(50), "{p99:?}");
    }
}

/// Quanto a guarda ocupa a thread que lê os eventos.
#[test]
fn guarda_nao_atrasa_a_captura() {
    struct Timed(Arc<Gate>, Mutex<Vec<Duration>>);
    impl Timed {
        fn time(&self, call: impl FnOnce(&Gate) -> Verdict) -> Verdict {
            let start = Instant::now();
            let verdict = call(&self.0);
            self.1.lock().unwrap().push(start.elapsed());
            verdict
        }
    }
    impl Tap for Timed {
        fn key(&self, key: KeyUsage, phase: Phase, repeat: Option<bool>) -> Verdict {
            self.time(|gate| gate.key(key, phase, repeat))
        }
        fn button(&self, button: u8, phase: Phase) -> Verdict {
            self.time(|gate| gate.button(button, phase))
        }
        fn motion(&self, dx: i32, dy: i32) -> Verdict {
            self.time(|gate| gate.motion(dx, dy))
        }
        fn scroll(&self, dx: i32, dy: i32, unit: ScrollUnit) -> Verdict {
            self.time(|gate| gate.scroll(dx, dy, unit))
        }
        fn unmapped(&self) -> Verdict {
            self.time(|gate| gate.unmapped())
        }
        fn state(&self, state: TapState) {
            self.0.state(state);
        }
    }

    let Some(server) = Server::start() else {
        return;
    };
    let hands = Hands::on(&server);
    let (gate, mut reader) = Gate::new(F8);
    gate.accept_proof();
    assert!(gate.engage());
    let timed = Arc::new(Timed(gate.clone(), Mutex::default()));
    let mut capture = server.platform().capture().unwrap();
    capture.start(CONTROL, timed.clone()).unwrap();
    let mut keys = 0;
    for round in 1..=200 {
        for _ in 0..10 {
            hands.motion(1, 1);
        }
        hands.tap(CODE_A);
        // Sem esperar, uma pausa da captura acabaria enchendo a fila da guarda.
        until("teclas na fila", || {
            reader.drain(&mut |c| keys += u32::from(matches!(c, Captured::Key { .. })));
            keys == 2 * round
        });
    }
    capture.stop();
    let spent = std::mem::take(&mut *timed.1.lock().unwrap());
    let p99 = report("X11, evento dentro da guarda", spent).p99;
    assert!(p99 < Duration::from_micros(200), "{p99:?}");
}

#[test]
fn estado_perdido_nao_volta_sozinho() {
    let Some(server) = Server::start() else {
        return;
    };
    let (tap, log) = recorder();
    let mut capture = server.platform().capture().unwrap();
    capture.start(CONTROL, tap).unwrap();
    log.engaged();
    capture.stop();
    assert!(
        !log.rest().contains(&Seen::State(TapState::Engaged)),
        "parar não reativa"
    );
    server.client().assert_free();
}
