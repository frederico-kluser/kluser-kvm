//! Do clique na interface à entrega na janela focada, nos dois sentidos.
//! Cada processo de entrada usa exclusivamente o Xvfb criado aqui para sua ponta.
use std::path::Path;
use std::process::Command;
use std::sync::mpsc::channel;

use kkvm_workbench::{PATIENCE, until};
use x11rb::protocol::xproto::{ConnectionExt as _, InputFocus};

use super::{Side, ToWindow, find_by_address, finish, pair};

#[allow(dead_code)]
#[path = "../../../../../crates/platform-linux/tests/apoio/janela.rs"]
mod janela;
#[allow(dead_code)]
#[path = "../../../../../crates/platform-linux/tests/apoio/x.rs"]
mod x;

use janela::LabWindow;
use x::{CODE_A, CODE_B, CODE_F8, CODE_SHIFT, HEIGHT, Hands, Server, WIDTH};

fn missing(_: &str) -> bool {
    panic!("este ensaio precisa do Xvfb")
}

struct Seat {
    side: Side,
    lab: LabWindow,
    hands: Hands,
    screen: Server,
}

impl Seat {
    fn open(name: &'static str) -> Self {
        let screen = Server::start().expect("tela virtual");
        let lab = LabWindow::open(&[("DISPLAY", &screen.display)], &["--sem-moldura"]);
        lab.until("pronta");
        let hands = Hands::on(&screen);
        let client = &hands.client;
        until("foco na janela de ensaio", || {
            client.windows().into_iter().any(|(id, width)| {
                width > 1
                    && client
                        .conn
                        .set_input_focus(InputFocus::PARENT, id, 0u32)
                        .unwrap()
                        .check()
                        .is_ok()
            })
        });
        lab.until("foco 1");
        let driver = Path::new(env!("CARGO_BIN_EXE_lan-sim-janela"));
        let program = if std::env::var("KKVM_PACOTE_LINUX").as_deref() == Ok("1") {
            Path::new("/opt/kluser-kvm/kluser-kvm-agent").to_path_buf()
        } else {
            driver.with_file_name("kluser-kvm-agent")
        };
        assert!(program.is_file(), "compile o processo de entrada primeiro");
        let mut command = Command::new(driver);
        command
            .arg(name)
            .arg(program)
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .env_remove("XDG_RUNTIME_DIR")
            .env("XDG_SESSION_TYPE", "x11")
            .env("DISPLAY", &screen.display);
        let side = Side::launch(name, command, channel().1);
        Self {
            side,
            lab,
            hands,
            screen,
        }
    }
}

fn control(here: &mut Seat, there: &mut Seat) {
    let (a, b) = (&mut here.side, &mut there.side);
    there.hands.motion(-WIDTH, -HEIGHT);
    until("ponteiro no canto", || {
        there.hands.client.pointer() == (0, 0)
    });
    a.click("Controlar");
    a.ask(ToWindow::Miss("Pronto para receber".into()));
    find_by_address(a, b, false);
    a.see("Pronto para receber");
    a.click(format!("Controlar: {}", b.name));
    b.see(format!("{} quer usar este computador", a.name));
    b.click("Permitir");
    a.see("Teclado e mouse permitidos.");
    a.click("Testar a tecla");
    a.see("Aperte e solte F8.");
    here.hands.tap(CODE_F8);
    a.see("F8 funciona neste teclado.");
    a.click("Começar a controlar");
    a.see(format!("Controlando {}", b.name));
    b.see(format!("{} está usando este computador", a.name));

    here.hands.motion(40, 30);
    until("movimento em B", || {
        there.hands.client.pointer() == (40, 30)
    });
    here.hands.press(CODE_SHIFT);
    here.hands.tap(CODE_A);
    here.hands.button(3, true);
    here.hands.button(3, false);
    let lines = there.lab.until("botao Right sobe");
    let expected = [
        "tecla ShiftLeft desce 0",
        "tecla KeyA desce 0 \"A\"",
        "tecla KeyA sobe",
        "botao Right desce",
        "botao Right sobe",
    ];
    let transitions: Vec<_> = lines
        .iter()
        .filter(|line| line.starts_with("tecla ") || line.starts_with("botao "))
        .collect();
    assert_eq!(transitions.len(), expected.len());
    assert!(
        transitions
            .into_iter()
            .zip(expected)
            .all(|(line, part)| line.starts_with(part))
    );

    // A tecla ainda está fisicamente mantida no Xvfb de A quando B precisa soltar.
    here.hands.tap(CODE_F8);
    there.lab.until("tecla ShiftLeft sobe");
    a.see("Você encerrou o controle.");
    b.see(format!("{} encerrou o controle.", a.name));
    assert!(!there.hands.client.key_down(CODE_SHIFT));
    here.hands.release(CODE_SHIFT);
    for seat in [&*here, &*there] {
        seat.screen.client().assert_free();
        seat.hands.tap(CODE_B);
        let lines = seat.lab.until("tecla KeyB sobe");
        assert!(!lines.iter().any(|line| line.starts_with("tecla KeyA ")
            || line.starts_with("tecla F8 ")
            || line.starts_with("botao ")));
    }
    finish(&mut here.side, &mut there.side, false, false);
}

#[test]
#[ignore = "dois servidores X11 descartáveis com kluser-kvm-agent e a janela de ensaio"]
fn duas_mesas_x11() {
    assert!(
        std::env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted")
            || std::env::var("KKVM_VM_DESCARTAVEL").as_deref() == Ok("1")
    );
    let mut a = Seat::open("Mesa");
    let mut b = Seat::open("Sala");
    pair(&mut a.side, &mut b.side);
    control(&mut a, &mut b);
    control(&mut b, &mut a);
}
