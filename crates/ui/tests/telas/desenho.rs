//! Cada tela, em um retrato montado à mão: cabe na janela, tem nomes e dá para usar só com o teclado.

use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use egui::accessibility::is_input;
use egui::epaint::ClippedShape;
use egui::{Color32, Key, Rect, Rgba, Shape, Theme, Vec2, ViewportCommand, ViewportId, vec2};
use egui_kittest::kittest::NodeT;
use egui_kittest::wgpu::{WgpuTestRenderer, create_render_state, default_wgpu_setup};
use egui_kittest::{Harness, HarnessBuilder};
use egui_wgpu::RendererOptions;
use kkvm_engine::{
    Abilities, Command, Computer, Failure, ImageEnd, ImageStage, ImageView, Me, Notice, Outcome,
    PairingView, Receiving, SessionView, Snapshot, Stage, Standing,
};
use kkvm_identity::Identity;
use kkvm_ipc::{Capability, Ending, Rehearsal, Tally, Waiting};
use kkvm_lab::scene::{picture, read};
use kkvm_lan_signaling::LanError;
use kkvm_media::{Colors, Layout, Matrix, Screen, Watching};
use kkvm_net::{Interface, Kind, Subnet};
use kkvm_platform::{Availability, Backend, Function, Limitation, SessionKind};
use kkvm_session::{Cause, Grants, PeerId, Role};
use kkvm_ui::{MIN_SIZE, SIZE, Screens, apply_theme, install_viewer};
use kkvm_wire::{PointerMode, StopReason};
use kkvm_workbench::EXIT;
use kkvm_workbench::window::{control, texts};

/// Uma tela, com a aba a abrir.
struct Scene {
    name: &'static str,
    tab: &'static str,
    view: Snapshot,
}

/// As telas, o retrato que elas mostram e o que já pediram.
type State = (Screens, Snapshot, Vec<Command>);
type Stand = Harness<'static, State>;

/// Número da cena que aparece como a tela do outro computador.
const NUMBER: u32 = 0x00C0_FFEE;

#[test]
fn permissoes_do_mac_separam_o_seletor_da_gravacao_e_atualizam_nas_duas_telas() {
    use kkvm_engine::Engine;
    use kkvm_platform::DeviceError;
    use kkvm_ui::App;
    use kkvm_workbench::{Computer, until};

    let (computer, config) = Computer::new("Mesa");
    computer.desk.pretend(SessionKind::MacAqua);
    computer
        .desk
        .refuse(Function::Receive, Some(DeviceError::Permission));
    let app = App::new(Engine::start(config).expect("motor"));
    let mut stand = Harness::builder()
        .with_size([720., 1_500.])
        .with_context_setup(apply_theme)
        .build_ui_state(
            |ui, app: &mut App| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    assert!(control(&stand, "Atualizar").is_none());
    stand.state_mut().set_screen_permission(false);
    until("diagnóstico da entrada", || {
        stand.step();
        texts(&stand)
            .iter()
            .any(|t| t == "Teclado e mouse · negados")
    });
    assert!(
        texts(&stand)
            .iter()
            .any(|t| t == "Gravação de tela · pendente")
    );
    computer.desk.refuse(Function::Receive, None);
    control(&stand, "Atualizar").unwrap().click();
    stand.remove_cursor();
    until("nova consulta da entrada", || {
        stand.step();
        texts(&stand)
            .iter()
            .any(|t| t == "Teclado e mouse · permitidos")
    });
    assert!(stand.state_mut().take_permission_refresh());
    assert!(!stand.state_mut().take_permission_refresh());
    for button in ["Mais opções", "Ajustes"] {
        control(&stand, button).unwrap().click();
        stand.remove_cursor();
        stand.run_ok();
    }
    let labels = texts(&stand);
    assert!(labels.iter().any(|t| t == "Seletor de monitor do macOS"));
    assert!(
        labels
            .iter()
            .any(|t| t.contains("Gravação de Tela e Áudio"))
    );
    control(&stand, "Conferir de novo").unwrap().click();
    stand.remove_cursor();
    stand.run_ok();
    assert!(stand.state_mut().take_permission_refresh());
    stand.state_mut().set_screen_permission(true);
    stand.run_ok();
    let labels = texts(&stand);
    assert!(labels.iter().any(|t| t == "Gravação de tela · permitida"));
    assert!(
        !labels
            .iter()
            .any(|t| t.contains("Gravação de Tela e Áudio"))
    );
}

/// A tela do outro computador, parada em uma imagem.
fn on_air() -> Screen {
    let colors = Colors {
        matrix: Matrix::Bt709,
        full: false,
    };
    let (watching, reel) = Watching::new(|| {});
    reel.show(picture((1_280, 720), NUMBER, Layout::Nv12, colors));
    let screen = watching.screen();
    // Descartar um dos dois lados apagaria a imagem.
    std::mem::forget((watching, reel));
    screen
}

fn somebody() -> PeerId {
    Identity::ephemeral().id()
}

fn in_two_minutes() -> Instant {
    Instant::now() + Duration::from_secs(120)
}

fn interface(name: &str, label: &str, kind: Kind, address: [u8; 4]) -> Interface {
    Interface {
        index: 1,
        name: name.into(),
        label: label.into(),
        kind,
        subnets: vec![Subnet {
            address: address.into(),
            prefix: 24,
        }],
    }
}

fn capability(function: Function, availability: Availability) -> Capability {
    let denied = availability != Availability::Granted;
    Capability {
        function,
        availability,
        backend: Some(Backend::Simulated),
        limitations: vec![Limitation::SecureSequences],
        help: denied.then(|| {
            "Abra Ajustes do Sistema, Privacidade e Segurança, Acessibilidade, e ligue o Kluser KVM.".into()
        }),
    }
}

fn abilities(control: Availability) -> Option<Abilities> {
    Some(Abilities {
        session: SessionKind::MacAqua,
        list: vec![
            capability(Function::Control, control),
            capability(Function::Receive, Availability::Granted),
            capability(Function::ShareScreen, Availability::NotRequested),
            capability(Function::Discover, Availability::Granted),
        ],
    })
}

/// O programa aberto, com uma rede e nenhum computador conhecido.
fn idle() -> Snapshot {
    let wired = interface("en0", "Ethernet", Kind::Wired, [192, 0, 2, 10]);
    Snapshot {
        online: None,
        me: Me {
            public_key: somebody(),
            nickname: "Mesa".into(),
            short_id: "K7QF-M2XD-9TRB".into(),
            ephemeral: false,
            exit_key: EXIT,
        },
        interface: Some(wired.name.clone()),
        interfaces: vec![wired],
        searching: false,
        trusted_reception: false,
        code_listening: false,
        code_paused: false,
        direct_access: Vec::new(),
        pending_display: None,
        can_save_display: true,
        receiving: None,
        computers: Vec::new(),
        pairing: None,
        session: None,
        outcome: None,
        abilities: abilities(Availability::Granted),
        notice: None,
        locked: false,
        video_checked: true,
        can_show: true,
        can_watch: true,
    }
}

fn computers() -> Vec<Computer> {
    let address = |last| Some(SocketAddr::from(([192, 0, 2, last], 19446)));
    let computer = |nickname: &str, last, standing| Computer {
        peer: matches!(standing, Standing::Available | Standing::Known).then(somebody),
        nickname: nickname.into(),
        short_id: Some("P4WN-6HGT-ZL82".into()),
        address: address(last),
        standing,
    };
    vec![
        computer("Sala", 20, Standing::Available),
        computer("Notebook", 21, Standing::Known),
        computer("Visita", 22, Standing::Stranger(true)),
        computer("Outro andar", 23, Standing::Stranger(false)),
        computer("Antigo", 24, Standing::Incompatible),
        computer("Calado", 25, Standing::Silent(LanError::NoAnswer)),
    ]
}

fn session(role: Role, stage: Stage) -> SessionView {
    let limited = matches!(stage, Stage::Ready | Stage::Arming | Stage::Active);
    SessionView {
        reach: None,
        route: None,
        role,
        peer: somebody(),
        nickname: "Sala".into(),
        stage,
        grants: Grants {
            input: true,
            video: stage == Stage::Invited,
        },
        proven: false,
        rehearsal: None,
        waiting: None,
        mode: PointerMode::Relative,
        limitations: match limited {
            true => vec![Limitation::SecureSequences, Limitation::SystemShortcuts],
            false => Vec::new(),
        },
        monitors: (0, Vec::new()),
        image: ImageView::default(),
        rtt: limited.then_some(Duration::from_micros(700)),
        until: (stage != Stage::Active).then(in_two_minutes),
        since: (stage == Stage::Active).then(Instant::now),
    }
}

fn scenes() -> Vec<Scene> {
    let scene = |name, tab, view| Scene { name, tab, view };
    let during = |name, session| {
        let view = Snapshot {
            session: Some(session),
            ..idle()
        };
        scene(name, "", view)
    };
    let ready = session(Role::Controller, Stage::Ready);
    // Com a imagem da tela permitida, nesta etapa.
    let with_image = |role, stage, image, ended| {
        let mut session = session(role, stage);
        session.grants.video = true;
        (session.image.stage, session.image.ended) = (image, ended);
        session
    };
    let choosing = ImageStage::Choosing;
    let seen = on_air();
    let over_image = |stage, image| {
        let mut session = with_image(Role::Controller, stage, image, None);
        session.image.screen = Some(seen.clone());
        session
    };
    vec![
        scene("inicio", "", {
            let mut view = idle();
            view.code_listening = true;
            view.receiving = Some(Receiving {
                addresses: vec![SocketAddr::from(([192, 168, 4, 11], 19446))],
                pairing: true,
                until: None,
            });
            view
        }),
        scene("inicio-salvos", "", {
            let mut view = idle();
            view.code_listening = true;
            view.receiving = Some(Receiving {
                addresses: vec![SocketAddr::from(([10, 20, 30, 40], 19446))],
                pairing: true,
                until: None,
            });
            view.computers = computers();
            view
        }),
        scene("internet", "Internet", idle()),
        scene(
            "internet-codigo",
            "Internet",
            Snapshot {
                online: Some(kkvm_engine::OnlineView {
                    stage: kkvm_engine::AccessStage::Code,
                    peers: Vec::new(),
                    visible_until: None,
                    updating: false,
                }),
                ..idle()
            },
        ),
        scene("internet-visivel", "Internet", {
            let computers = computers();
            let peers = computers[0].peer.into_iter().collect();
            Snapshot {
                online: Some(kkvm_engine::OnlineView {
                    stage: kkvm_engine::AccessStage::Ready,
                    peers,
                    visible_until: Some(in_two_minutes()),
                    updating: false,
                }),
                computers,
                ..idle()
            }
        }),
        during(
            "convite-internet",
            SessionView {
                reach: Some(kkvm_net::Reach::Any),
                ..session(Role::Receiver, Stage::Invited)
            },
        ),
        during(
            "internet-relay",
            SessionView {
                reach: Some(kkvm_net::Reach::RelayOnly),
                route: Some(kkvm_net::RouteKind::Relay(kkvm_net::RelayTransport::Tls)),
                ..session(Role::Controller, Stage::Active)
            },
        ),
        scene("controlar", "Controlar", {
            Snapshot {
                searching: true,
                computers: computers(),
                ..idle()
            }
        }),
        scene("controlar-vazio", "Controlar", {
            let wifi = interface("en1", "Wi-Fi", Kind::WiFi, [198, 51, 100, 7]);
            let mut view = idle();
            view.interfaces.push(wifi);
            view.interface = None;
            view.abilities = abilities(Availability::Denied);
            view.me.ephemeral = true;
            view
        }),
        scene("controlar-sem-confirmacao", "Controlar", {
            Snapshot {
                computers: computers(),
                abilities: abilities(Availability::Unverified),
                ..idle()
            }
        }),
        scene("receber", "Receber", idle()),
        scene("recebendo", "Receber", {
            Snapshot {
                receiving: Some(Receiving {
                    addresses: vec![([192, 0, 2, 10], 19446).into()],
                    pairing: true,
                    until: Some(in_two_minutes()),
                }),
                ..idle()
            }
        }),
        scene("ajustes", "Ajustes", {
            Snapshot {
                computers: computers(),
                abilities: abilities(Availability::Denied),
                ..idle()
            }
        }),
        scene("parear", "", {
            Snapshot {
                pairing: Some(PairingView {
                    nickname: "Sala".into(),
                    number: (1..=12).map(|n| format!("{:05}", n * 8_317)).collect(),
                    name_taken: true,
                    confirmed_here: false,
                    until: in_two_minutes(),
                }),
                ..idle()
            }
        }),
        scene("fim-sem-imagem", "Controlar", {
            Snapshot {
                outcome: Some(Outcome {
                    online: false,
                    role: Role::Controller,
                    peer: somebody(),
                    nickname: "Sala".into(),
                    started: true,
                    cause: Cause::VideoLost,
                    failure: None,
                    ending: Some(Ending {
                        reason: StopReason::ImageLost,
                        by_peer: false,
                        device: None,
                        released: 0,
                        kept: 0,
                        failed: 0,
                        tally: Tally::default(),
                    }),
                    image: Some(ImageEnd::Decoder),
                }),
                ..idle()
            }
        }),
        scene("fim", "Controlar", {
            Snapshot {
                outcome: Some(Outcome {
                    online: false,
                    role: Role::Controller,
                    peer: somebody(),
                    nickname: "Sala".into(),
                    started: false,
                    cause: Cause::LinkLost,
                    failure: Some(Failure::NoDirectPath),
                    ending: None,
                    image: None,
                }),
                notice: Some(Notice::StuckKeys),
                ..idle()
            }
        }),
        during("pedindo", session(Role::Controller, Stage::Asking)),
        during("pedido", session(Role::Receiver, Stage::Invited)),
        during("conectando", session(Role::Controller, Stage::Connecting)),
        during("conectado", ready.clone()),
        during("tecla-testada", {
            SessionView {
                proven: true,
                rehearsal: Some(Rehearsal::Proven),
                ..ready
            }
        }),
        during(
            "imagem-a-escolher",
            with_image(Role::Controller, Stage::Ready, choosing, None),
        ),
        during("imagem-que-falhou", {
            let late = Some(ImageEnd::Late);
            with_image(Role::Controller, Stage::Ready, ImageStage::Off, late)
        }),
        during("conectado-com-imagem", {
            SessionView {
                proven: true,
                rehearsal: Some(Rehearsal::Proven),
                ..over_image(Stage::Ready, ImageStage::Live)
            }
        }),
        during("quase-la-com-imagem", {
            SessionView {
                waiting: Some(Waiting::Capture),
                limitations: vec![Limitation::CrossEdge],
                ..over_image(Stage::Arming, ImageStage::Live)
            }
        }),
        during("quase-la", {
            SessionView {
                waiting: Some(Waiting::Capture),
                limitations: vec![Limitation::CrossEdge],
                ..session(Role::Controller, Stage::Arming)
            }
        }),
        during("controlando", session(Role::Controller, Stage::Active)),
        during("controlando-com-imagem", {
            over_image(Stage::Active, ImageStage::Live)
        }),
        during("controlando-imagem-parada", {
            over_image(Stage::Active, ImageStage::Stalled)
        }),
        during("controlando-monitor-mudou", {
            let mut session = over_image(Stage::Active, ImageStage::Live);
            session.image.held = true;
            session
        }),
        during("vai-ser-controlado", session(Role::Receiver, Stage::Ready)),
        during(
            "escolher-monitor",
            with_image(Role::Receiver, Stage::Ready, choosing, None),
        ),
        during("controlado", session(Role::Receiver, Stage::Active)),
        during("controlado-com-imagem", {
            with_image(Role::Receiver, Stage::Active, ImageStage::Live, None)
        }),
        during("controlado-imagem-parada", {
            with_image(Role::Receiver, Stage::Active, ImageStage::Stalled, None)
        }),
        during("encerrando", session(Role::Receiver, Stage::Leaving)),
    ]
}

/// Uma janela deste tamanho, ainda vazia.
fn window(size: Vec2, scale: f32, theme: Theme) -> HarnessBuilder<State> {
    Harness::builder()
        .with_size(size)
        .with_pixels_per_point(scale)
        .with_theme(theme)
        .with_context_setup(apply_theme)
}

/// Abre a tela em uma janela deste tamanho.
fn open(scene: &Scene, size: Vec2, scale: f32, theme: Theme) -> Stand {
    fill(window(size, scale, theme), scene)
}

fn fill(window: HarnessBuilder<State>, scene: &Scene) -> Stand {
    let mut stand = window.build_ui_state(
        |ui, (screens, view, asks): &mut State| asks.extend(screens.show(ui, view)),
        (Screens::default(), scene.view.clone(), Vec::new()),
    );
    if !scene.tab.is_empty() && control(&stand, "Mais opções").is_some() {
        control(&stand, "Mais opções").unwrap().click();
        stand.remove_cursor();
        stand.run_ok();
    }
    if !scene.tab.is_empty() {
        control(&stand, scene.tab).expect("aba").click();
        stand.remove_cursor();
    }
    stand.run_ok();
    stand
}

/// Nomes dos controles ligados.
fn controls(stand: &Stand) -> BTreeSet<String> {
    let nodes = stand
        .root()
        .children_recursive()
        .map(|n| n.accesskit_node());
    nodes
        .filter(|n| is_input(n.role()) && !n.is_disabled())
        .filter_map(|n| n.label())
        .collect()
}

/// Uma tela de notebook comum em cada escala, e a menor janela permitida.
#[test]
fn tudo_cabe_na_largura_em_qualquer_escala() {
    let screen = vec2(1_366.0, 700.0);
    let sizes = [1.0, 1.25, 1.5, 2.0].map(|scale| (screen / scale, scale));
    for scene in scenes() {
        for (size, scale) in [sizes.as_slice(), &[(MIN_SIZE.into(), 2.0)]].concat() {
            let stand = open(&scene, size, scale, Theme::Dark);
            let place = format!("{} em {size:?}, escala {scale}", scene.name);
            for node in stand.root().children_recursive() {
                let consumer = node.accesskit_node();
                let Some(text) = consumer.label().or_else(|| consumer.value()) else {
                    continue;
                };
                let rect = node.rect();
                assert!(
                    rect.left() >= 0.0 && rect.right() <= size.x + 0.5,
                    "{place}: “{text}” em {rect:?}"
                );
            }
            // O botão de sair fica à vista sem rolar a tela.
            if scene.view.session.is_some() {
                let exit = ["Recusar", "Cancelar", "Encerrar"]
                    .into_iter()
                    .find_map(|name| control(&stand, name));
                let rect = exit.unwrap_or_else(|| panic!("{place}: sem saída")).rect();
                assert!(rect.bottom() <= size.y, "{place}: saída em {rect:?}");
            }
        }
    }
}

#[test]
fn o_teclado_alcanca_todos_os_controles() {
    for scene in scenes() {
        let mut stand = open(&scene, SIZE.into(), 1.0, Theme::Dark);
        std::thread::sleep(Duration::from_millis(10));
        let mut reached = BTreeSet::new();
        // Os botões que autorizam ligam depois de um instante.
        let deadline = Instant::now() + Duration::from_millis(700);
        while Instant::now() < deadline {
            stand.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        let expected = controls(&stand);
        for _ in 0..expected.len() + 3 {
            stand.key_press(Key::Tab);
            stand.step();
            let nodes = stand.root().children_recursive();
            reached.extend(
                nodes
                    .filter(|n| n.is_focused())
                    .filter_map(|n| n.accesskit_node().label()),
            );
        }
        if scene
            .view
            .session
            .as_ref()
            .is_some_and(|s| s.role == Role::Controller && s.stage == Stage::Active)
        {
            // Nada reage ao teclado durante o controle.
            assert!(reached.is_empty(), "{reached:?}");
            continue;
        }
        let missing: Vec<_> = expected.difference(&reached).collect();
        assert!(missing.is_empty(), "{}: {missing:?}", scene.name);
    }
}

/// Contraste entre duas cores, como a WCAG define.
fn contrast(a: Color32, b: Color32) -> f32 {
    let light = |color: Color32| {
        let [r, g, b, _] = Rgba::from(color).to_array();
        0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
    };
    light(a).max(light(b)) / light(a).min(light(b))
}

/// Cada texto à vista, com a cor dele e a do fundo em que está. Os apagados, de controles desligados, ficam de fora.
fn inks(stand: &Stand) -> Vec<(String, Color32, Color32)> {
    fn flatten<'s>(clip: Rect, shape: &'s Shape, all: &mut Vec<(Rect, &'s Shape)>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|s| flatten(clip, s, all)),
            shape => all.push((clip, shape)),
        }
    }
    let mut shapes = Vec::new();
    for ClippedShape {
        clip_rect, shape, ..
    } in &stand.output().shapes
    {
        flatten(*clip_rect, shape, &mut shapes);
    }
    let mut inks = Vec::new();
    for (n, (clip, shape)) in shapes.iter().enumerate() {
        let Shape::Text(text) = shape else { continue };
        let place = text.visual_bounding_rect().center();
        let mut points = text
            .galley
            .rows
            .iter()
            .flat_map(|row| &row.visuals.mesh.vertices);
        let Some(point) = points.next().filter(|_| clip.contains(place)) else {
            continue;
        };
        let ink = match text.override_text_color {
            Some(ink) => ink,
            None if point.color == Color32::PLACEHOLDER => text.fallback_color,
            None => point.color,
        };
        if ink.a() < u8::MAX || text.opacity_factor < 1.0 {
            continue;
        }
        let behind = shapes[..n].iter().filter_map(|(clip, shape)| match shape {
            Shape::Rect(r) if clip.contains(place) && r.rect.contains(place) => Some(r.fill),
            _ => None,
        });
        let back = behind.fold(Color32::TRANSPARENT, Color32::blend);
        inks.push((text.galley.text().to_owned(), ink, back));
    }
    inks
}

/// O mínimo da WCAG para texto comum, nos dois temas.
#[test]
fn todo_texto_se_le_sobre_o_fundo_em_que_esta() {
    let mut stands = Vec::new();
    for scene in scenes() {
        for theme in [Theme::Dark, Theme::Light] {
            stands.push((scene.name, theme, open(&scene, SIZE.into(), 1.0, theme)));
        }
    }
    // Os botões que autorizam ligam depois de um instante.
    std::thread::sleep(Duration::from_millis(700));
    for (name, theme, stand) in &mut stands {
        stand.step();
        let inks = inks(stand);
        assert!(inks.len() > 2, "{name}: {inks:?}");
        for (text, ink, back) in inks {
            let found = contrast(ink, back);
            assert!(
                back.is_opaque() && found >= 4.5,
                "{name}, {theme:?}: “{text}” tem contraste {found:.1}, com {ink:?} sobre {back:?}"
            );
        }
    }
}

/// Quem controla e quem é controlado leem a mesma informação essencial.
#[test]
fn o_controle_fica_escrito_nos_dois_lados() {
    let text = |name: &str| {
        let stand = open(&named(name), SIZE.into(), 1.0, Theme::Light);
        texts(&stand).join("\n")
    };
    for here in ["controlando", "controlando-com-imagem"].map(text) {
        for expected in ["Controlando Sala", "F8 para voltar", "Encerrar"] {
            assert!(here.contains(expected), "{here}");
        }
    }
    let there = text("controlado");
    for expected in ["Sala está usando este computador", "aperte F8", "Encerrar"] {
        assert!(there.contains(expected), "{there}");
    }
    // Onde a tecla pode não ser vista, como no Wayland, a janela não a promete.
    let mut unsure = named("controlado");
    let session = unsure.view.session.as_mut().unwrap();
    session.limitations.push(Limitation::StopByButton);
    let there = texts(&open(&unsure, SIZE.into(), 1.0, Theme::Light)).join("\n");
    assert!(
        there.contains("use o botão Encerrar") && !there.contains("F8"),
        "{there}"
    );
}

fn named(name: &str) -> Scene {
    let scene = scenes().into_iter().find(|s| s.name == name);
    scene.expect("tela")
}

/// Dá voltas até algo acontecer, por um tempo curto.
fn soon(stand: &mut Stand, what: &str, test: impl Fn(&Stand) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !test(stand) {
        assert!(Instant::now() < deadline, "esperando {what}");
        std::thread::sleep(Duration::from_millis(5));
        stand.step();
    }
}

/// Tamanhos pedidos à janela no último quadro.
fn maximized(stand: &Stand) -> Vec<bool> {
    let window = stand.output().viewport_output.get(&ViewportId::ROOT);
    let commands = window.into_iter().flat_map(|w| &w.commands);
    commands
        .filter_map(|c| match c {
            ViewportCommand::Maximized(large) => Some(*large),
            _ => None,
        })
        .collect()
}

/// Com o teclado preso, uma janela parada enquanto cresce encerraria o controle. Ela cresce antes, a imagem vai
/// para o lugar dela, e só então o motor ouve que é para começar.
#[test]
fn com_imagem_a_janela_se_arruma_antes_de_comecar() {
    let mut stand = open(
        &named("conectado-com-imagem"),
        SIZE.into(),
        1.0,
        Theme::Dark,
    );
    let width = |stand: &Stand| {
        control(stand, "Tela de Sala")
            .expect("imagem")
            .rect()
            .width()
    };
    let small = width(&stand);
    let begin = "Começar a controlar";
    soon(&mut stand, "o botão", |stand| {
        controls(stand).contains(begin)
    });
    stand.state_mut().2.clear();
    control(&stand, begin).expect("botão").click();
    let clicked = Instant::now();
    stand.step();
    assert_eq!(maximized(&stand), [true]);
    stand.step();
    assert!(width(&stand) > 2.0 * small);
    assert!(controls(&stand).contains("Encerrar"));
    soon(&mut stand, "o pedido", |stand| {
        stand.state().2.iter().any(|c| matches!(c, Command::Arm(_)))
    });
    assert!(clicked.elapsed() >= Duration::from_millis(300));
    // O tamanho novo chegou antes, e nada é pedido duas vezes.
    let size = |w: f32| (w * 256.0).round() as u32;
    let expected = size(width(&stand));
    for _ in 0..5 {
        stand.step();
    }
    let asks = &stand.state().2;
    assert!(
        matches!(asks[..], [Command::Canvas { width, .. }, Command::Arm(_)] if width == expected),
        "{asks:?}"
    );

    // No fim, a janela volta ao tamanho de antes, e o motor esquece o da imagem.
    stand.state_mut().1 = named("controlando-com-imagem").view;
    stand.step();
    assert!(maximized(&stand).is_empty());
    stand.state_mut().1 = named("controlar").view;
    stand.step();
    assert_eq!(maximized(&stand), [false]);
    let last = stand.state().2.last();
    assert!(
        matches!(
            last,
            Some(Command::Canvas {
                width: 0,
                height: 0
            })
        ),
        "{last:?}"
    );
}

/// Sem a imagem que a pessoa esperava, começar volta a ser uma decisão dela.
#[test]
fn a_imagem_que_cai_antes_de_comecar_devolve_a_escolha() {
    let mut stand = open(
        &named("conectado-com-imagem"),
        SIZE.into(),
        1.0,
        Theme::Dark,
    );
    let begin = "Começar a controlar";
    soon(&mut stand, "o botão", |stand| {
        controls(stand).contains(begin)
    });
    control(&stand, begin).expect("botão").click();
    stand.step();
    let image = &mut stand.state_mut().1.session.as_mut().expect("sessão").image;
    *image = ImageView {
        ended: Some(ImageEnd::Late),
        ..ImageView::default()
    };
    soon(&mut stand, "a escolha", |stand| {
        controls(stand).contains(begin)
    });
    std::thread::sleep(Duration::from_millis(500));
    stand.step();
    let asks = &stand.state().2;
    assert!(
        !asks.iter().any(|c| matches!(c, Command::Arm(_))),
        "{asks:?}"
    );
}

/// O sistema não diz se a permissão está completa. A ajuda aparece, e só Ajustes oferece pedir de novo.
#[test]
fn o_que_o_sistema_nao_confirma_nao_parece_um_erro() {
    let asks = |scene: &str, tab, abilities: Option<Abilities>| {
        let mut scene = named(scene);
        (scene.tab, scene.view.abilities) = (tab, abilities);
        let stand = open(&scene, SIZE.into(), 1.0, Theme::Light);
        let helps = texts(&stand)
            .iter()
            .any(|t| t.starts_with("Abra Ajustes do Sistema"));
        let offered = controls(&stand).contains("Pedir permissão: Controlar outro computador");
        (helps, offered)
    };
    let unsure = || abilities(Availability::Unverified);
    assert_eq!(asks("controlar", "Controlar", unsure()), (true, false));
    assert_eq!(asks("controlar", "Ajustes", unsure()), (true, true));
    let denied = abilities(Availability::Denied);
    assert_eq!(asks("controlar", "Controlar", denied), (true, true));
}

/// Grava a abertura, a cópia e o preenchimento, a 30 quadros por segundo.
/// Só há eventos da bancada. Não inicia o motor nem toca a área de transferência real.
#[test]
#[ignore = "grava a demonstração com dados fictícios em KKVM_TELAS"]
fn gravar_movimento() {
    let folder = std::env::var_os("KKVM_TELAS").expect("KKVM_TELAS com a pasta de destino");
    let folder = std::path::PathBuf::from(folder);
    std::fs::create_dir_all(&folder).expect("pasta");
    let state = create_render_state(default_wgpu_setup(), RendererOptions::PREDICTABLE);
    let mut stand = window(SIZE.into(), 1.5, Theme::Light)
        .renderer(WgpuTestRenderer::from_render_state(state))
        .with_step_dt(1. / 30.)
        .build_ui_state(
            |ui, (screens, view, asks): &mut State| {
                // Os quadros de inicialização da bancada ainda não têm relógio.
                if ui.input(|i| i.raw.time.is_some()) {
                    asks.extend(screens.show(ui, view));
                } else {
                    ui.ctx().all_styles_mut(|s| s.animation_time = 0.15);
                }
            },
            (Screens::default(), named("inicio-salvos").view, vec![]),
        );
    let mut pos = egui::pos2(574., 171.);
    let mut from = pos;
    for frame in 0..144 {
        let (start, end, target) = match frame {
            0..=49 => (12, 33, "Copiar"),
            50..=98 => (50, 71, "Código do outro computador"),
            _ => (99, 123, "Conectar"),
        };
        if frame == start {
            from = pos;
        }
        if (start..=end).contains(&frame) {
            let to = control(&stand, target).expect("alvo").rect().center();
            let t = (frame - start) as f32 / (end - start) as f32;
            pos = from + (to - from) * (t * t * (3. - 2. * t));
        }
        let input = stand.input_mut();
        input.time = Some(1. + f64::from(frame) / 30.);
        input.events.push(egui::Event::PointerMoved(pos));
        if matches!(frame, 38 | 41 | 75 | 78) {
            input.events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: matches!(frame, 38 | 75),
                modifiers: egui::Modifiers::NONE,
            });
        }
        if frame == 88 {
            input.events.push(egui::Event::Paste("400 010 359".into()));
        }
        stand.step();
        assert!(stand.state().2.is_empty());
        if frame == 45 {
            assert!(control(&stand, "Copiado").is_some());
        }
        stand
            .render()
            .expect("quadro")
            .save(folder.join(format!("{frame:03}.png")))
            .expect("gravar");
    }
}

/// Grava uma imagem de cada tela na pasta de `KKVM_TELAS`, para olhar.
#[test]
#[ignore = "precisa de um adaptador gráfico, mesmo que por software"]
fn gravar_imagens() {
    const SCALE: f32 = 1.5;
    let folder = std::env::var_os("KKVM_TELAS").expect("KKVM_TELAS com a pasta de destino");
    let folder = std::path::PathBuf::from(folder);
    std::fs::create_dir_all(&folder).expect("pasta");
    for scene in scenes() {
        for (theme, suffix) in [(Theme::Dark, "escuro"), (Theme::Light, "claro")] {
            let state = create_render_state(default_wgpu_setup(), RendererOptions::PREDICTABLE);
            install_viewer(&state);
            let renderer = WgpuTestRenderer::from_render_state(state);
            let window = window(SIZE.into(), SCALE, theme).renderer(renderer);
            let mut stand = fill(window, &scene);
            let deadline = Instant::now() + Duration::from_millis(700);
            while Instant::now() < deadline {
                stand.step();
                std::thread::sleep(Duration::from_millis(20));
            }
            let image = stand.render().expect("imagem");
            // A tela do outro computador aparece mesmo onde o leitor de tela diz que ela está.
            if ["conectado-com-imagem", "controlando-com-imagem"].contains(&scene.name) {
                let place = control(&stand, "Tela de Sala").expect("imagem").rect();
                let place = (place * SCALE).round();
                let rgb = |x, y| {
                    let (x, y) = (place.left() as u32 + x, place.top() as u32 + y);
                    let [r, g, b, _] = image.get_pixel(x, y).0;
                    [r, g, b]
                };
                let size = (place.width() as u32, place.height() as u32);
                assert_eq!(read(size, rgb), Ok(NUMBER), "{}", scene.name);
            }
            let path = folder.join(format!("{}-{suffix}.png", scene.name));
            image.save(path).expect("arquivo");
            if scene.name == "inicio-salvos" {
                stand.set_size(vec2(MIN_SIZE[0], 820.));
                stand.run_ok();
                stand
                    .render()
                    .expect("janela estreita")
                    .save(folder.join(format!("inicio-estreito-{suffix}.png")))
                    .expect("arquivo");
            }
        }
    }
}

#[test]
fn internet_so_envia_o_codigo_mascarado_quando_a_pessoa_pede() {
    let mut stand = open(&named("internet-codigo"), SIZE.into(), 1.0, Theme::Light);
    let name = "Código de uso único do autenticador";
    control(&stand, name).unwrap().click();
    stand.step();
    control(&stand, name).unwrap().type_text("123456");
    stand.step();
    assert!(!texts(&stand).join(" ").contains("123456"));
    assert!(stand.state().2.is_empty());
    control(&stand, "Enviar código").unwrap().click();
    stand.step();
    assert_eq!(
        stand.state().2,
        [Command::SubmitCode(String::from("123456").into())]
    );
    stand.step();
    assert!(
        control(&stand, "Enviar código")
            .unwrap()
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn sair_do_desafio_descarta_o_codigo_ainda_nao_enviado() {
    let mut stand = open(&named("internet-codigo"), SIZE.into(), 1.0, Theme::Dark);
    let name = "Código de uso único do autenticador";
    control(&stand, name).unwrap().click();
    stand.step();
    control(&stand, name).unwrap().type_text("123456");
    stand.step();
    assert!(
        !control(&stand, "Enviar código")
            .unwrap()
            .accesskit_node()
            .is_disabled()
    );
    stand.state_mut().1 = named("internet").view;
    stand.step();
    stand.state_mut().1 = named("internet-codigo").view;
    stand.step();
    assert!(
        control(&stand, "Enviar código")
            .unwrap()
            .accesskit_node()
            .is_disabled()
    );
    assert!(stand.state().2.is_empty());
}

#[test]
fn opcao_de_relay_vai_no_convite_e_aparece_na_sessao() {
    let mut stand = open(&named("internet-visivel"), SIZE.into(), 1.0, Theme::Dark);
    let peer = stand.state().1.online.as_ref().unwrap().peers[0];
    assert!(control(&stand, "Procurar na rede").is_none());
    control(&stand, "Usar só relay").unwrap().click();
    stand.step();
    assert!(stand.state().2.is_empty());
    control(&stand, "Controlar: Sala").unwrap().click();
    stand.step();
    assert_eq!(
        stand.state().2,
        [Command::ConnectOnline {
            peer,
            reach: kkvm_net::Reach::RelayOnly,
            video: false
        }]
    );
    let active = open(&named("internet-relay"), SIZE.into(), 1.0, Theme::Dark);
    assert!(texts(&active).join(" ").contains("Internet · relay TLS"));
    let invite = open(&named("convite-internet"), SIZE.into(), 1.0, Theme::Light);
    assert!(texts(&invite).join(" ").contains("revela o endereço"));
}

#[test]
fn so_copia_a_chave_publica_a_pedido_e_sem_fazer_contato() {
    fn copied(stand: &Stand) -> Vec<&str> {
        stand
            .output()
            .platform_output
            .commands
            .iter()
            .filter_map(|command| match command {
                egui::OutputCommand::CopyText(text) => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }
    let mut stand = open(&named("internet"), SIZE.into(), 1.0, Theme::Light);
    let me = &stand.state().1.me;
    let public = me.public_key;
    let key = data_encoding::HEXLOWER.encode(&public);
    assert!(copied(&stand).is_empty());
    assert!(!texts(&stand).join(" ").contains(&key));
    assert!(!kkvm_ui::report(&stand.state().1).contains(&key));
    assert!(!format!("{me:?}").contains(&format!("{public:?}")));
    control(&stand, "Copiar chave pública").unwrap().click();
    stand.step();
    let values = copied(&stand);
    assert_eq!(values.len(), 1);
    assert!(kkvm_signal::files::parse_key(values[0]) == Some(public));
    stand.step();
    assert!(copied(&stand).is_empty());
    assert!(stand.state().2.is_empty());
    assert!(!texts(&stand).join(" ").contains(&key));
}

#[test]
fn o_cadastro_avisa_se_a_chave_muda_e_bloqueia_a_copia_apos_controle_remoto() {
    let mut scene = named("internet");
    scene.view.me.ephemeral = true;
    let mut stand = open(&scene, SIZE.into(), 1.0, Theme::Dark);
    assert!(texts(&stand).join(" ").contains("Esta chave é temporária"));
    stand.state_mut().1.locked = true;
    stand.run_ok();
    assert!(
        control(&stand, "Copiar chave pública")
            .unwrap()
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn abrir_a_aba_nao_faz_contato_e_so_aceita_https() {
    let mut stand = open(&named("internet"), SIZE.into(), 1.0, Theme::Light);
    assert!(stand.state().2.is_empty());
    let field = "Endereço HTTPS do servidor";
    control(&stand, field).unwrap().click();
    stand.step();
    control(&stand, field)
        .unwrap()
        .type_text("http://kvm.example.com");
    stand.step();
    control(&stand, "Entrar no servidor").unwrap().click();
    stand.step();
    assert!(stand.state().2.is_empty());
    stand.run_ok();
    assert!(texts(&stand).join(" ").contains("Use só o endereço"));
}

#[test]
fn inicio_copia_o_codigo_sem_espacos_uma_vez_e_confirma() {
    fn clipboard(stand: &Stand) -> Vec<&str> {
        stand
            .output()
            .platform_output
            .commands
            .iter()
            .filter_map(|command| match command {
                egui::OutputCommand::CopyText(text) => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    let mut stand = open(&named("inicio"), SIZE.into(), 1.0, Theme::Light);
    assert!(texts(&stand).iter().any(|t| t == "400 010 359"));
    assert!(clipboard(&stand).is_empty());
    control(&stand, "Copiar").unwrap().click();
    stand.step();
    assert_eq!(clipboard(&stand), ["400010359"]);
    stand.step();
    assert!(texts(&stand).iter().any(|t| t == "Copiado"));
    assert!(clipboard(&stand).is_empty());
    assert!(stand.state().2.is_empty());
}

#[test]
fn inicio_pausar_interrompe_a_recepcao_e_ativar_pede_para_voltar() {
    let mut stand = open(&named("inicio"), SIZE.into(), 1.0, Theme::Dark);
    control(&stand, "Pausar").unwrap().click();
    stand.step();
    assert_eq!(stand.state().2, [Command::CodeReception(false)]);

    // A tela só muda quando o motor confirma que fechou a escuta.
    let view = &mut stand.state_mut().1;
    view.code_paused = true;
    view.code_listening = false;
    view.receiving = None;
    stand.remove_cursor();
    stand.run_ok();
    assert!(control(&stand, "Pausar").is_none());
    assert!(control(&stand, "Copiar").is_none());
    assert!(!texts(&stand).join(" ").contains("400 010 359"));
    assert_eq!(stand.state().2, [Command::CodeReception(false)]);
    control(&stand, "Ativar código").unwrap().click();
    stand.step();
    assert_eq!(
        stand.state().2,
        [Command::CodeReception(false), Command::CodeReception(true)]
    );
}

#[test]
fn inicio_enter_recusa_codigo_proprio_ou_invalido_e_envia_o_colado_uma_vez() {
    fn paste(stand: &mut Stand, text: &str) {
        control(stand, "Código do outro computador")
            .unwrap()
            .click();
        stand.step();
        stand.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
        stand.step();
        stand
            .input_mut()
            .events
            .push(egui::Event::Paste(text.into()));
        stand.step();
        assert!(stand.state().2.is_empty());
    }

    let mut stand = open(&named("inicio"), SIZE.into(), 1.0, Theme::Light);
    for (text, error) in [
        ("400 010 359", "seu código"),
        ("400010360", "Confira os números"),
    ] {
        paste(&mut stand, text);
        stand.key_press(Key::Enter);
        stand.step();
        assert!(stand.state().2.is_empty());
        assert!(texts(&stand).join(" ").contains(error));
    }
    // A porta alternativa também faz parte dos quinze dígitos copiados.
    paste(&mut stand, "400010360541236");
    assert!(!texts(&stand).join(" ").contains("Confira os números"));
    stand.key_press(Key::Enter);
    stand.step();
    stand.step();
    assert_eq!(
        stand.state().2,
        [Command::ConnectCode(SocketAddr::from((
            [192, 168, 4, 12],
            54123
        )))]
    );
}

#[test]
fn inicio_na_menor_largura_com_codigo_de_quinze_digitos_e_nome_longo() {
    let mut scene = named("inicio-salvos");
    scene.view.receiving.as_mut().unwrap().addresses =
        vec![SocketAddr::from(([192, 168, 4, 11], 54123))];
    let name = "Estação de produção de vídeos do estúdio";
    scene.view.computers[0].nickname = name.into();
    for theme in [Theme::Dark, Theme::Light] {
        // A altura deixa os computadores salvos à vista sem rolar.
        let size = vec2(MIN_SIZE[0], 1_500.0);
        let stand = open(&scene, size, 2.0, theme);
        assert!(texts(&stand).iter().any(|t| t == "400 010 350 541 234"));
        assert!(control(&stand, &format!("Ver tela: {name}")).is_some());
        for node in stand.root().children_recursive() {
            let accessible = node.accesskit_node();
            if let Some(text) = accessible.label().or_else(|| accessible.value()) {
                let rect = node.rect();
                assert!(
                    rect.left() >= 0.0 && rect.right() <= size.x + 0.5,
                    "{theme:?}: “{text}” em {rect:?}"
                );
            }
        }
    }
}
