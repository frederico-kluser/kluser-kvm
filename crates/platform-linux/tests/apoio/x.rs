//! Servidor X11 descartável, dispositivo físico simulado e aplicativo de destino.

use std::io::{BufRead, BufReader, IoSlice};
use std::process::{Child, Command, Stdio};
use std::time::Instant;

use kkvm_platform::Platform;
use kkvm_platform_linux::detect::Environment;
use x11rb::connection::{Connection as _, RequestConnection as _};
use x11rb::protocol::Event;
use x11rb::protocol::xinput::{
    self, ConnectionExt as _, DEVICE_BUTTON_PRESS_EVENT, DEVICE_BUTTON_RELEASE_EVENT,
    DEVICE_KEY_PRESS_EVENT, DEVICE_KEY_RELEASE_EVENT, DEVICE_MOTION_NOTIFY_EVENT,
};
use x11rb::protocol::xproto::{
    ConnectionExt as _, CreateWindowAux, EventMask, GrabMode, GrabStatus, InputFocus,
    KEY_PRESS_EVENT, KEY_RELEASE_EVENT, MOTION_NOTIFY_EVENT, Window, WindowClass,
};
use x11rb::protocol::xtest::{self, ConnectionExt as _};
use x11rb::rust_connection::RustConnection;
use x11rb::{COPY_DEPTH_FROM_PARENT, COPY_FROM_PARENT, CURRENT_TIME};

use super::{PATIENCE, missing};

pub const WIDTH: i32 = 1_280;
pub const HEIGHT: i32 = 720;

/// Códigos do servidor para as teclas usadas nos testes.
pub const CODE_A: u8 = 38;
pub const CODE_B: u8 = 56;
pub const CODE_SHIFT: u8 = 50;
pub const CODE_F8: u8 = 74;

pub struct Server {
    child: Child,
    pub display: String,
}

impl Server {
    /// Uma tecla mantida não repete antes de o teste acabar: a repetição não pode aparecer só
    /// porque a máquina demorou.
    pub fn start() -> Option<Self> {
        Self::with(&[])
    }

    /// Com repetição automática, e rápida, para os testes que esperam por ela.
    pub fn repeating() -> Option<Self> {
        Self::with(&["-ardelay", "60", "-arinterval", "10"])
    }

    /// O servidor escolhe um display livre e o informa quando já aceita conexões.
    pub fn with(extra: &[&str]) -> Option<Self> {
        let spawned = Command::new("Xvfb")
            .args(["-displayfd", "1", "-screen", "0"])
            .arg(format!("{WIDTH}x{HEIGHT}x24"))
            .args(["-nolisten", "tcp", "-noreset", "-ac"])
            .args(["-ardelay", "60000"])
            .args(extra)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let mut child = match spawned {
            Ok(child) => child,
            Err(_) => {
                missing("Xvfb");
                return None;
            }
        };
        let mut number = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut number)
            .unwrap();
        let number: u32 = number
            .trim()
            .parse()
            .expect("o Xvfb não informou o display");
        Some(Self {
            child,
            display: format!(":{number}"),
        })
    }

    pub fn environment(&self) -> Environment {
        Environment {
            display: Some(self.display.clone()),
            ..Environment::default()
        }
    }

    pub fn platform(&self) -> Box<dyn Platform> {
        kkvm_platform_linux::open(self.environment())
    }

    pub fn client(&self) -> Client {
        Client::connect(&self.display)
    }

    /// Queda abrupta.
    pub fn kill(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Outro programa da mesma sessão.
pub struct Client {
    pub conn: RustConnection,
    pub root: Window,
}

impl Client {
    pub fn connect(display: &str) -> Self {
        let (conn, screen) = RustConnection::connect(Some(display)).unwrap();
        let root = conn.setup().roots[screen].root;
        Self { conn, root }
    }

    pub fn sync(&self) {
        self.conn.get_input_focus().unwrap().reply().unwrap();
    }

    pub fn pointer(&self) -> (i32, i32) {
        let at = self.conn.query_pointer(self.root).unwrap().reply().unwrap();
        (at.root_x.into(), at.root_y.into())
    }

    /// Se a tecla está pressionada para a sessão inteira, venha de onde vier.
    pub fn key_down(&self, code: u8) -> bool {
        let keys = self.conn.query_keymap().unwrap().reply().unwrap().keys;
        keys[usize::from(code / 8)] >> (code % 8) & 1 == 1
    }

    /// Botões pressionados para a sessão inteira, um bit por botão.
    pub fn buttons(&self) -> u16 {
        let at = self.conn.query_pointer(self.root).unwrap().reply().unwrap();
        u16::from(at.mask) >> 8 & 0x1F
    }

    pub fn try_keyboard(&self) -> GrabStatus {
        let asked = self.conn.grab_keyboard(
            false,
            self.root,
            CURRENT_TIME,
            GrabMode::ASYNC,
            GrabMode::ASYNC,
        );
        asked.unwrap().reply().unwrap().status
    }

    pub fn try_pointer(&self) -> GrabStatus {
        let asked = self.conn.grab_pointer(
            false,
            self.root,
            EventMask::NO_EVENT,
            GrabMode::ASYNC,
            GrabMode::ASYNC,
            x11rb::NONE,
            x11rb::NONE,
            CURRENT_TIME,
        );
        asked.unwrap().reply().unwrap().status
    }

    pub fn ungrab(&self) {
        self.conn.ungrab_keyboard(CURRENT_TIME).unwrap();
        self.conn.ungrab_pointer(CURRENT_TIME).unwrap();
        self.sync();
    }

    /// Prova que ninguém prende a entrada, e não prende nada depois. O servidor pode atender uma
    /// conexão antiga antes de quem acabou de soltar: logo depois de um aviso, use uma nova.
    pub fn assert_free(&self) {
        assert_eq!(self.try_keyboard(), GrabStatus::SUCCESS, "teclado preso");
        assert_eq!(self.try_pointer(), GrabStatus::SUCCESS, "ponteiro preso");
        self.ungrab();
    }

    /// Entrada fabricada pelo XTEST, como a de outros programas de automação.
    pub fn synthetic_key(&self, code: u8, down: bool) {
        let kind = if down {
            KEY_PRESS_EVENT
        } else {
            KEY_RELEASE_EVENT
        };
        self.conn
            .xtest_fake_input(kind, code, CURRENT_TIME, self.root, 0, 0, 0)
            .unwrap()
            .check()
            .unwrap();
    }

    pub fn synthetic_move(&self, dx: i16, dy: i16) {
        self.conn
            .xtest_fake_input(MOTION_NOTIFY_EVENT, 1, CURRENT_TIME, self.root, dx, dy, 0)
            .unwrap()
            .check()
            .unwrap();
    }

    /// Janelas de primeiro nível visíveis, com largura.
    pub fn windows(&self) -> Vec<(Window, u16)> {
        let tree = self.conn.query_tree(self.root).unwrap().reply().unwrap();
        tree.children
            .into_iter()
            .filter_map(|window| {
                let size = self.conn.get_geometry(window).ok()?.reply().ok()?;
                Some((window, size.width))
            })
            .collect()
    }
}

/// Teclado e mouse físicos do Xvfb. O XTEST também sabe falar por um dispositivo escolhido, e os
/// dois do Xvfb não têm a marca do XTEST: para o servidor e para o adaptador, são físicos.
pub struct Hands {
    pub client: Client,
    first_event: u8,
    keyboard: u8,
    mouse: u8,
}

impl Hands {
    pub fn on(server: &Server) -> Self {
        let client = server.client();
        let conn = &client.conn;
        let first_event = conn
            .extension_information(xinput::X11_EXTENSION_NAME)
            .unwrap()
            .unwrap()
            .first_event;
        conn.xinput_xi_query_version(2, 2).unwrap().reply().unwrap();
        let devices = conn
            .xinput_xi_query_device(xinput::Device::ALL)
            .unwrap()
            .reply()
            .unwrap()
            .infos;
        let named = |name: &[u8]| {
            let device = devices.iter().find(|d| d.name == name);
            u8::try_from(device.expect("dispositivo do Xvfb").deviceid).unwrap()
        };
        let (keyboard, mouse) = (named(b"Xvfb keyboard"), named(b"Xvfb mouse"));
        Self {
            client,
            first_event,
            keyboard,
            mouse,
        }
    }

    fn fake(&self, kind: u8, detail: u8, device: u8) {
        self.client
            .conn
            .xtest_fake_input(
                self.first_event + kind,
                detail,
                CURRENT_TIME,
                self.client.root,
                0,
                0,
                device,
            )
            .unwrap()
            .check()
            .unwrap();
    }

    pub fn press(&self, code: u8) {
        self.fake(DEVICE_KEY_PRESS_EVENT, code, self.keyboard);
    }

    pub fn release(&self, code: u8) {
        self.fake(DEVICE_KEY_RELEASE_EVENT, code, self.keyboard);
    }

    pub fn tap(&self, code: u8) {
        self.press(code);
        self.release(code);
    }

    pub fn button(&self, button: u8, down: bool) {
        let kind = if down {
            DEVICE_BUTTON_PRESS_EVENT
        } else {
            DEVICE_BUTTON_RELEASE_EVENT
        };
        self.fake(kind, button, self.mouse);
    }

    /// Movimento relativo. Precisa de dois eventos no mesmo pedido, o que a biblioteca não monta.
    pub fn motion(&self, dx: i32, dy: i32) {
        let conn = &self.client.conn;
        let opcode = conn
            .extension_information(xtest::X11_EXTENSION_NAME)
            .unwrap()
            .unwrap()
            .major_opcode;
        let mut request = vec![opcode, xtest::FAKE_INPUT_REQUEST];
        request.extend(17u16.to_ne_bytes());
        // deviceKeyButtonPointer: `detail` 1 pede deslocamento, e o último byte é o dispositivo.
        let mut pointer = [0u8; 32];
        pointer[0] = self.first_event + DEVICE_MOTION_NOTIFY_EVENT;
        pointer[1] = 1;
        pointer[31] = self.mouse;
        request.extend(pointer);
        // deviceValuator: dois eixos a partir do zero.
        let mut axes = [0u8; 32];
        axes[0] = self.first_event;
        axes[1] = self.mouse;
        axes[6] = 2;
        axes[8..12].copy_from_slice(&dx.to_ne_bytes());
        axes[12..16].copy_from_slice(&dy.to_ne_bytes());
        request.extend(axes);
        conn.send_request_without_reply(&[IoSlice::new(&request)], Vec::new())
            .unwrap()
            .check()
            .unwrap();
    }
}

/// Aplicativo comum, com foco, que relata só o que o servidor lhe entrega.
pub struct App {
    pub client: Client,
    pub window: Window,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Got {
    Press(u8),
    Release(u8),
    ButtonPress(u8),
    ButtonRelease(u8),
    Motion(i16, i16),
}

impl App {
    pub fn on(server: &Server) -> Self {
        let client = server.client();
        let window = client.conn.generate_id().unwrap();
        let attributes = CreateWindowAux::new().override_redirect(1).event_mask(
            EventMask::KEY_PRESS
                | EventMask::KEY_RELEASE
                | EventMask::BUTTON_PRESS
                | EventMask::BUTTON_RELEASE
                | EventMask::POINTER_MOTION,
        );
        client
            .conn
            .create_window(
                COPY_DEPTH_FROM_PARENT,
                window,
                client.root,
                0,
                0,
                WIDTH as u16,
                HEIGHT as u16,
                0,
                WindowClass::INPUT_OUTPUT,
                COPY_FROM_PARENT,
                &attributes,
            )
            .unwrap();
        client.conn.map_window(window).unwrap();
        client
            .conn
            .set_input_focus(InputFocus::PARENT, window, CURRENT_TIME)
            .unwrap();
        client.sync();
        Self { client, window }
    }

    fn convert(event: Event) -> Option<Got> {
        Some(match event {
            Event::KeyPress(e) => Got::Press(e.detail),
            Event::KeyRelease(e) => Got::Release(e.detail),
            Event::ButtonPress(e) => Got::ButtonPress(e.detail),
            Event::ButtonRelease(e) => Got::ButtonRelease(e.detail),
            Event::MotionNotify(e) => Got::Motion(e.root_x, e.root_y),
            _ => return None,
        })
    }

    /// Tudo o que o servidor já decidiu entregar até agora.
    pub fn received(&self) -> Vec<Got> {
        self.client.sync();
        let mut got = Vec::new();
        while let Some(event) = self.client.conn.poll_for_event().unwrap() {
            got.extend(Self::convert(event));
        }
        got
    }

    /// Espera até `last`, e devolve tudo o que veio antes dele também.
    pub fn until(&self, last: Got) -> Vec<Got> {
        let start = Instant::now();
        let mut got = Vec::new();
        loop {
            while let Some(event) = self.client.conn.poll_for_event().unwrap() {
                got.extend(Self::convert(event));
                if got.last() == Some(&last) {
                    return got;
                }
            }
            assert!(
                start.elapsed() < PATIENCE,
                "{last:?} não chegou; antes veio {got:?}"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}
