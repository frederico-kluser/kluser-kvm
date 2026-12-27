//! V01: a imagem da tela em uma sessão, com captura, codificador e decodificador simulados.

use std::sync::Arc;
use std::time::Duration;

use crate::bancada::{
    A, BOTH, EXIT, Side, arm, ask_with_image, begin, paired, press, rehearse, release, until,
};
use kkvm_engine::{Command, ImageEnd, ImageStage, Outcome, Snapshot, Stage};
use kkvm_media::{Area, End, Format, Quality, Screen};
use kkvm_platform::{Held, Monitor, Phase};
use kkvm_session::{Cause, Limits};
use kkvm_wire::{PointerMode, VideoEnd};

/// O monitor de um computador simulado.
const SCREEN: Area = Area {
    x: 0,
    y: 0,
    width: 1_920,
    height: 1_080,
};
const CLICK: Held = Held::Button(1);

/// Conecta com a imagem permitida, e o seletor de quem recebe abre.
fn connect(a: &Side, b: &Side) {
    ask_with_image(a, b);
    b.ask(Command::Decide(Some(BOTH)));
    until("o seletor", || b.projector.is_asking());
    for side in [a, b] {
        side.wait_stage(Stage::Ready);
        side.wait_image(ImageStage::Choosing);
    }
}

/// A pessoa em quem recebe escolhe o monitor, e a imagem aparece.
fn show(a: &Side, b: &Side) {
    b.projector.choose(Some(SCREEN));
    a.wait_image(ImageStage::Live);
    b.wait_image(ImageStage::Live);
}

/// Dá à imagem metade do tamanho do monitor e começa com o ponteiro sobre ela.
fn begin_over_image(a: &Side, b: &Side) {
    let [width, height] = [SCREEN.width, SCREEN.height].map(|side| side / 2 * 256);
    a.ask(Command::Canvas { width, height });
    let absolute = PointerMode::Absolute;
    a.wait("ponteiro sobre a imagem", |v| {
        v.session.as_ref().is_some_and(|s| s.mode == absolute)
    });
    rehearse(a);
    a.ask(Command::Arm(absolute));
    for side in [a, b] {
        side.wait_stage(Stage::Active);
    }
}

/// Espera a imagem mostrar o monitor como ele está agora.
fn wait_current(side: &Side) {
    side.wait("imagem do lugar novo", |v| {
        v.session.as_ref().is_some_and(|s| !s.image.held)
    });
}

fn screen(side: &Side) -> Option<Screen> {
    side.view().session.as_ref()?.image.screen.clone()
}

/// A cor que aparece na janela.
fn shade(side: &Side) -> Option<u8> {
    let (_, picture) = screen(side)?.latest()?;
    Some(picture.planes.plane(0).bytes[0])
}

/// Espera a imagem acabar por este motivo, com a sessão ainda de pé.
fn wait_ended(side: &Side, why: ImageEnd) -> Arc<Snapshot> {
    side.wait(&format!("{why:?}"), |v| {
        v.session.as_ref().is_some_and(|s| {
            let image = &s.image;
            image.stage == ImageStage::Off && image.ended == Some(why)
        })
    })
}

/// Nada fica aberto depois de a imagem acabar.
fn nothing_left(sides: [&Side; 2]) {
    for side in sides {
        until("tudo fechado", || side.projector.in_use() == [0; 3]);
    }
}

fn ends(a: &Side, b: &Side) -> [Outcome; 2] {
    let ends = [a.wait_end(), b.wait_end()];
    nothing_left([a, b]);
    ends
}

/// Clica com quem controla. Se o clique não pode valer, só a tecla seguinte chega.
fn click(a: &Side, b: &Side, works: bool) {
    // O lugar da imagem chega ao processo de entrada por um pipe, logo antes de o retrato mudar.
    std::thread::sleep(Duration::from_millis(100));
    a.desk.hold(CLICK, Phase::Down);
    a.desk.hold(CLICK, Phase::Up);
    a.desk.tap(A);
    let clicked = [Phase::Down, Phase::Up].map(|phase| kkvm_lab::Seen::Held(CLICK, phase));
    let mut expected = if works { clicked.to_vec() } else { Vec::new() };
    expected.extend([press(A), release(A)]);
    b.wait_seen(&expected);
}

#[test]
fn a_imagem_aparece_antes_do_controle_e_some_no_fim() {
    let [a, b] = paired();
    connect(&a, &b);
    // Com a outra pessoa ainda no seletor, ninguém começa.
    rehearse(&a);
    a.ask(Command::Arm(PointerMode::Relative));
    std::thread::sleep(Duration::from_millis(300));
    a.wait_stage(Stage::Ready);
    assert_eq!(screen(&a), None);

    show(&a, &b);
    let view = a.view();
    let session = view.session.as_ref().expect("sessão");
    assert_eq!(
        (session.image.monitor, session.image.ended),
        (Some(0), None)
    );
    for color in [40, 200] {
        b.projector.paint(color);
        until("a cor nova", || shade(&a) == Some(color));
    }
    // Quem é visto não assiste a nada.
    assert_eq!(screen(&b), None);

    arm(&a, &b);
    click(&a, &b, true);
    b.projector.paint(90);
    until("a cor nova", || shade(&a) == Some(90));

    let shown = screen(&a).expect("imagem");
    a.desk.tap(EXIT);
    let [here, there] = ends(&a, &b);
    assert!(here.is_expected() && there.is_expected());
    assert!(shown.latest().is_none(), "a última imagem foi apagada");
    assert_eq!(b.projector.pickers(), 1);
}

#[test]
fn o_ponteiro_anda_sobre_a_imagem_enquanto_ela_esta_em_dia() {
    let [a, b] = paired();
    connect(&a, &b);
    show(&a, &b);
    // Sem saber onde a imagem está na janela, não há ponteiro sobre ela.
    rehearse(&a);
    a.ask(Command::Arm(PointerMode::Absolute));
    begin_over_image(&a, &b);

    // 96 pixels sobre a imagem são 192 no monitor. O ponteiro parte do meio.
    a.desk.motion(96 * 256, 0);
    let near = |(x, y): (i64, i64)| (x - 1_151 * 256).abs() <= 256 && (y - 539 * 256).abs() <= 256;
    until("o ponteiro", || near(b.desk.cursor()));
    click(&a, &b, true);

    // A captura trava sem avisar: ninguém clica no que não está vendo.
    b.projector.freeze(true);
    a.wait_image(ImageStage::Stalled);
    click(&a, &b, false);
    let before = b.desk.cursor();
    a.desk.motion(9_999, 9_999);
    click(&a, &b, false);
    assert_eq!(b.desk.cursor(), before);
    b.projector.freeze(false);
    a.wait_image(ImageStage::Live);
    click(&a, &b, true);

    // O monitor muda de lugar: até a imagem nova chegar, um clique cairia no lugar errado.
    b.desk.set_monitors(vec![Monitor {
        index: 0,
        x: -1_280,
        y: 0,
        width: 1_280,
        height: 720,
        scale_milli: 1_500,
        primary: true,
    }]);
    a.wait("geometria nova", |v| {
        let session = v.session.as_ref().expect("sessão");
        session.monitors.1[0].x == -1_280 && session.image.monitor.is_none()
    });
    click(&a, &b, false);
    b.projector.choose(Some(Area {
        x: -1_280,
        y: 0,
        width: 1_280,
        height: 720,
    }));
    a.wait("monitor reconhecido", |v| {
        let session = v.session.as_ref().expect("sessão");
        session.image.monitor == Some(0)
    });
    wait_current(&a);
    click(&a, &b, true);
    a.desk.tap(EXIT);
    ends(&a, &b);
}

/// Dois monitores iguais, e o mostrado passa a ser o outro. Nada na imagem antiga denuncia a troca.
#[test]
fn a_imagem_do_lugar_antigo_nao_recebe_clique_do_novo() {
    let [a, b] = paired();
    let monitor = |index: u8| Monitor {
        index,
        x: 1_920 * i32::from(index),
        y: 0,
        width: 1_920,
        height: 1_080,
        scale_milli: 1_000,
        primary: index == 0,
    };
    b.desk.set_monitors(vec![monitor(0), monitor(1)]);
    connect(&a, &b);
    show(&a, &b);
    begin_over_image(&a, &b);
    click(&a, &b, true);
    let cursor = b.desk.cursor();
    assert!(cursor.0 < 1_920 * 256);

    // A captura já disse o lugar novo, mas nenhum quadro dele chegou.
    b.projector.freeze(true);
    let x = 1_920;
    b.projector.choose(Some(Area { x, ..SCREEN }));
    let view = a.wait("o lugar novo", |v| {
        let session = v.session.as_ref().expect("sessão");
        session.image.monitor == Some(1)
    });
    assert!(view.session.as_ref().expect("sessão").image.held);
    click(&a, &b, false);
    assert_eq!(b.desk.cursor(), cursor);
    b.projector.freeze(false);
    wait_current(&a);
    click(&a, &b, true);
    assert!(b.desk.cursor().0 > 1_920 * 256);
    // O mesmo lugar outra vez não interrompe nada.
    b.projector.choose(Some(Area { x, ..SCREEN }));
    click(&a, &b, true);
}

/// Com o ponteiro relativo, quem controla também pode estar olhando para a imagem.
#[test]
fn com_a_imagem_parada_ninguem_clica() {
    let [a, b] = paired();
    connect(&a, &b);
    show(&a, &b);
    rehearse(&a);
    arm(&a, &b);
    click(&a, &b, true);
    b.projector.freeze(true);
    let view = a.wait_image(ImageStage::Stalled);
    assert!(view.session.as_ref().expect("sessão").image.held);
    click(&a, &b, false);
    b.projector.freeze(false);
    a.wait_image(ImageStage::Live);
    click(&a, &b, true);
}

/// Um computador que não acompanha a própria tela mostra menos e, se nem assim der, nada. O teclado não espera por
/// ela, e ela volta sozinha.
#[test]
fn a_imagem_diminui_para_e_volta_conforme_da() {
    let [a, b] = paired();
    connect(&a, &b);
    show(&a, &b);
    begin_over_image(&a, &b);
    let wait_quality = |rate: u32, pixels: u32| {
        until(&format!("{pixels} pixels a {rate} quadros"), || {
            let asked = b.projector.asked();
            asked.is_some_and(|(_, q)| (q.rate, q.pixels) == (rate, pixels))
        });
    };
    wait_quality(60, Quality::FULL.pixels);
    b.projector.lag(Duration::from_millis(300));
    wait_quality(30, 1_280 * 720);
    click(&a, &b, true);
    b.projector.lag(Duration::from_millis(800));
    for side in [&a, &b] {
        side.wait_image(ImageStage::Stalled);
    }
    click(&a, &b, false);
    // Volta com uma imagem diferente. Uma indicação Live com o quadro antigo não basta.
    b.projector.paint(179);
    b.projector.lag(Duration::ZERO);
    for side in [&a, &b] {
        side.wait_image(ImageStage::Live);
    }
    until("imagem nova depois da pausa", || shade(&a) == Some(179));
    wait_current(&a);
    click(&a, &b, true);
    // O teste de congestionamento exige a volta a 1080p60 em 20 s com banda conhecida.
    // Aqui a estimativa do loopback varia, mas têm de continuar chegando quadros.
    b.projector.paint(63);
    until("segunda imagem nova", || shade(&a) == Some(63));
}

/// Uma imagem deitada de um monitor em pé, ou o contrário, não diz onde um clique cairia.
#[test]
fn a_imagem_precisa_ter_a_forma_do_monitor() {
    let [a, b] = paired();
    let standing = Area {
        width: 1_080,
        height: 1_920,
        ..SCREEN
    };
    let monitor = |area: Area| Monitor {
        index: 0,
        x: area.x,
        y: area.y,
        width: area.width,
        height: area.height,
        scale_milli: 1_000,
        primary: true,
    };
    b.desk.set_monitors(vec![monitor(standing)]);
    connect(&a, &b);
    b.projector.choose(Some(standing));
    a.wait_image(ImageStage::Live);
    let (width, height) = (270 * 256, 480 * 256);
    a.ask(Command::Canvas { width, height });
    let mode = |mode| move |v: &Snapshot| v.session.as_ref().is_some_and(|s| s.mode == mode);
    a.wait("ponteiro sobre a imagem", mode(PointerMode::Absolute));
    // A captura que não acompanha a rotação continua mandando a imagem em pé.
    b.projector.distort(true);
    a.wait("ponteiro solto", mode(PointerMode::Relative));
    b.projector.distort(false);
    a.wait("ponteiro sobre a imagem", mode(PointerMode::Absolute));
}

#[test]
fn fechar_o_seletor_segue_sem_imagem() {
    let [a, b] = paired();
    connect(&a, &b);
    b.projector.end(End::Cancelled);
    wait_ended(&a, ImageEnd::There(VideoEnd::Stopped));
    wait_ended(&b, ImageEnd::Capture(End::Cancelled));

    // Pode ter sido sem querer: quem controla pede de novo, e desta vez é ele quem desiste.
    a.ask(Command::AskImage);
    until("o seletor", || b.projector.is_asking());
    assert_eq!(b.projector.pickers(), 2);
    a.ask(Command::StopImage);
    wait_ended(&a, ImageEnd::Here);
    wait_ended(&b, ImageEnd::There(VideoEnd::Stopped));
    nothing_left([&a, &b]);

    begin(&a, &b);
    // Com o controle em curso, o seletor do outro lado seria respondido por quem controla.
    a.ask(Command::AskImage);
    click(&a, &b, true);
    assert_eq!(b.projector.pickers(), 2);
}

#[test]
fn quem_recebe_para_de_mostrar() {
    // Com o ponteiro solto, o controle continua sem a imagem.
    let [a, b] = paired();
    connect(&a, &b);
    show(&a, &b);
    rehearse(&a);
    arm(&a, &b);
    let shown = screen(&a).expect("imagem");
    b.ask(Command::StopImage);
    wait_ended(&a, ImageEnd::There(VideoEnd::Revoked));
    assert!(shown.latest().is_none());
    nothing_left([&a, &b]);
    click(&a, &b, true);
    a.desk.tap(EXIT);
    ends(&a, &b);

    // Com o ponteiro sobre ela, termina.
    let [a, b] = paired();
    connect(&a, &b);
    show(&a, &b);
    begin_over_image(&a, &b);
    b.ask(Command::StopImage);
    let [here, there] = ends(&a, &b);
    assert_eq!(
        (here.cause, there.cause),
        (Cause::VideoLost, Cause::PeerStop)
    );
    let why = "Sala deixou de mostrar a tela. O controle foi encerrado.";
    assert_eq!(here.to_string(), why);
    let why = "Você deixou de mostrar a tela. O controle foi encerrado.";
    assert_eq!(there.to_string(), why);
}

#[test]
fn depois_de_retirada_a_permissao_nao_volta_na_mesma_sessao() {
    let [a, b] = paired();
    connect(&a, &b);
    show(&a, &b);
    // Parar pelo próprio sistema também é deixar de mostrar.
    b.projector.end(End::Cancelled);
    for (side, why) in [
        (&a, ImageEnd::There(VideoEnd::Revoked)),
        (&b, ImageEnd::Capture(End::Cancelled)),
    ] {
        let view = wait_ended(side, why);
        assert!(!view.session.as_ref().expect("sessão").grants.video);
    }
    a.ask(Command::AskImage);
    begin(&a, &b);
    assert_eq!(b.projector.pickers(), 1);
}

#[test]
fn a_imagem_que_falha_so_encerra_o_que_ja_comecou() {
    let [a, b] = paired();
    connect(&a, &b);
    show(&a, &b);
    b.projector.end(End::SourceGone);
    wait_ended(&a, ImageEnd::There(VideoEnd::Failed));
    wait_ended(&b, ImageEnd::Capture(End::SourceGone));
    nothing_left([&a, &b]);

    a.ask(Command::AskImage);
    until("o seletor", || b.projector.is_asking());
    show(&a, &b);
    begin(&a, &b);
    a.projector.break_decoder();
    let [here, there] = ends(&a, &b);
    assert_eq!(here.cause, Cause::VideoLost);
    assert!(!here.is_expected() && !there.is_expected());
    let why = "Este computador não conseguiu abrir a imagem. O controle foi encerrado.";
    assert_eq!(here.to_string(), why);
    let why = "Mesa não conseguiu abrir a imagem. O controle foi encerrado.";
    assert_eq!(there.to_string(), why);
}

#[test]
fn sem_formato_em_comum_ninguem_ve_um_seletor() {
    let [a, b] = kkvm_workbench::group(["Mesa", "Sala"], Limits::default());
    a.0.projector.speaks(&[], &[Format::Vp8]);
    b.0.projector.speaks(&[Format::H264], &[]);
    let [a, b] = [a, b].map(Side::from);
    ask_with_image(&a, &b);
    assert!(!a.view().can_show && !b.view().can_watch);
    b.ask(Command::Decide(Some(BOTH)));
    wait_ended(&a, ImageEnd::There(VideoEnd::NoFormat));
    wait_ended(&b, ImageEnd::NoFormat);
    assert_eq!(b.projector.pickers(), 0);
    begin(&a, &b);
}

/// Sem o codificador preferido, a imagem segue com o de reserva.
#[test]
fn sem_o_codificador_do_sistema_vale_o_de_reserva() {
    let [a, b] = kkvm_workbench::group(["Mesa", "Sala"], Limits::default());
    b.0.projector.speaks(&[Format::Vp8], &[Format::H264]);
    let [a, b] = [a, b].map(Side::from);
    connect(&a, &b);
    show(&a, &b);
    let format = b.projector.asked().map(|(format, _)| format);
    assert_eq!(format, Some(Format::Vp8));
}

#[test]
fn cinquenta_vezes_e_nada_sobra() {
    let [a, b] = paired();
    connect(&a, &b);
    for n in 0..50 {
        if n > 0 {
            a.ask(Command::AskImage);
            until("o seletor", || b.projector.is_asking());
        }
        match n % 3 {
            // Fecha o seletor.
            0 => b.projector.end(End::Cancelled),
            // Desiste antes da escolha.
            1 => a.ask(Command::StopImage),
            _ => {
                b.projector.choose(Some(SCREEN));
                a.wait_image(ImageStage::Live);
                a.ask(Command::StopImage);
            }
        }
        for side in [&a, &b] {
            side.wait_image(ImageStage::Off);
        }
        nothing_left([&a, &b]);
    }
    assert_eq!(b.projector.pickers(), 50);
    begin(&a, &b);
    click(&a, &b, true);
}
