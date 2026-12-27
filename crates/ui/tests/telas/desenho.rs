//! Cada tela, em um retrato montado à mão: cabe na janela, tem nomes e dá para usar só com o teclado.

use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use egui::accessibility::is_input;
use egui::epaint::ClippedShape;
use egui::{Color32, Key, Rect, Rgba, Shape, Theme, Vec2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::NodeT;
use kkvm_engine::{
    Abilities, Command, Computer, Failure, ImageEnd, ImageStage, ImageView, Me, Notice, Outcome,
    PairingView, Receiving, SessionView, Snapshot, Stage, Standing,
};
use kkvm_identity::Identity;
use kkvm_ipc::{Capability, Rehearsal, Waiting};
use kkvm_lan_signaling::LanError;
use kkvm_net::{Interface, Kind, Subnet};
use kkvm_platform::{Availability, Backend, Function, Limitation, SessionKind};
use kkvm_session::{Cause, Grants, PeerId, Role};
use kkvm_ui::{MIN_SIZE, SIZE, Screens, apply_theme};
use kkvm_wire::PointerMode;
use kkvm_workbench::EXIT;
use kkvm_workbench::window::{control, texts};

/// Uma tela, com a aba a abrir.
struct Scene {
    name: &'static str,
    tab: &'static str,
    view: Snapshot,
}

type Stand = Harness<'static, (Screens, Snapshot, Vec<Command>)>;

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
        me: Me {
            nickname: "Mesa".into(),
            short_id: "K7QF-M2XD-9TRB".into(),
            ephemeral: false,
            exit_key: EXIT,
        },
        interface: Some(wired.name.clone()),
        interfaces: vec![wired],
        searching: false,
        receiving: None,
        computers: Vec::new(),
        pairing: None,
        session: None,
        outcome: None,
        abilities: abilities(Availability::Granted),
        notice: None,
        locked: false,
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
    vec![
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
                    until: in_two_minutes(),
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
        scene("fim", "Controlar", {
            Snapshot {
                outcome: Some(Outcome {
                    role: Role::Controller,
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
        during("quase-la", {
            SessionView {
                waiting: Some(Waiting::Capture),
                limitations: vec![Limitation::CrossEdge],
                ..session(Role::Controller, Stage::Arming)
            }
        }),
        during("controlando", session(Role::Controller, Stage::Active)),
        during("vai-ser-controlado", session(Role::Receiver, Stage::Ready)),
        during(
            "escolher-monitor",
            with_image(Role::Receiver, Stage::Ready, choosing, None),
        ),
        during("controlado", session(Role::Receiver, Stage::Active)),
        during("controlado-com-imagem", {
            with_image(Role::Receiver, Stage::Active, ImageStage::Live, None)
        }),
        during("encerrando", session(Role::Receiver, Stage::Leaving)),
    ]
}

/// Abre a tela em uma janela deste tamanho e espera os botões ligarem.
fn open(scene: &Scene, size: Vec2, scale: f32, theme: Theme) -> Stand {
    let mut stand = Harness::builder()
        .with_size(size)
        .with_pixels_per_point(scale)
        .with_theme(theme)
        .with_context_setup(apply_theme)
        .build_ui_state(
            |ui, (screens, view, asks): &mut (Screens, Snapshot, Vec<Command>)| {
                asks.extend(screens.show(ui, view));
            },
            (Screens::default(), scene.view.clone(), Vec::new()),
        );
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
        if scene.name == "controlando" {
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
        let scenes = scenes();
        let scene = scenes.iter().find(|s| s.name == name).expect("tela");
        texts(&open(scene, SIZE.into(), 1.0, Theme::Light)).join("\n")
    };
    let here = text("controlando");
    for expected in ["Controlando Sala", "F8 para voltar", "Encerrar"] {
        assert!(here.contains(expected), "{here}");
    }
    let there = text("controlado");
    for expected in ["Sala está usando este computador", "aperte F8", "Encerrar"] {
        assert!(there.contains(expected), "{there}");
    }
}

/// O sistema não diz se a permissão está completa. A ajuda aparece, e só Ajustes oferece pedir de novo.
#[test]
fn o_que_o_sistema_nao_confirma_nao_parece_um_erro() {
    let asks = |scene: &str, tab, abilities: Option<Abilities>| {
        let mut scene = scenes()
            .into_iter()
            .find(|s| s.name == scene)
            .expect("tela");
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

/// Grava uma imagem de cada tela na pasta de `KKVM_TELAS`, para olhar.
#[test]
#[ignore = "precisa de um adaptador gráfico, mesmo que por software"]
fn gravar_imagens() {
    let folder = std::env::var_os("KKVM_TELAS").expect("KKVM_TELAS com a pasta de destino");
    let folder = std::path::PathBuf::from(folder);
    std::fs::create_dir_all(&folder).expect("pasta");
    for scene in scenes() {
        for (theme, suffix) in [(Theme::Dark, "escuro"), (Theme::Light, "claro")] {
            let mut stand = open(&scene, SIZE.into(), 1.5, theme);
            let deadline = Instant::now() + Duration::from_millis(700);
            while Instant::now() < deadline {
                stand.step();
                std::thread::sleep(Duration::from_millis(20));
            }
            let image = stand.render().expect("imagem");
            let path = folder.join(format!("{}-{suffix}.png", scene.name));
            image.save(path).expect("arquivo");
        }
    }
}
