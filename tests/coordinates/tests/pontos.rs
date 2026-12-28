//! O caminho inteiro do ponteiro: da imagem que aparece na janela de quem controla até o monitor de quem recebe.
//!
//! As contas partem do lugar em que um leitor de tela encontra a imagem, e não do que as telas dizem ao motor.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use kkvm_platform::{Held, Monitor, Phase, SessionKind};
use kkvm_workbench::room::{A, B, Room};
use kkvm_workbench::steady;

/// A janela de quem controla ocupa a tela de um notebook comum, em pixels.
const WINDOW: [f32; 2] = [1_366.0, 700.0];
const SCALES: [f32; 4] = [1.0, 1.25, 1.5, 2.0];
/// Mais do que a imagem inteira, em 1/256 da unidade do mouse.
const FAR: i32 = 4_000 * 256;

/// Nove pontos: perto de cada canto e de cada lado, e o centro.
const ALONG: [f64; 3] = [0.05, 0.5, 0.95];

/// O principal, deitado, e outro em pé, à esquerda dele e mais alto. As origens são negativas.
const MONITORS: [Monitor; 2] = [
    Monitor {
        index: 0,
        x: 0,
        y: 0,
        width: 1_920,
        height: 1_080,
        scale_milli: 1_000,
        primary: true,
    },
    Monitor {
        index: 1,
        x: -1_440,
        y: -870,
        width: 1_440,
        height: 2_560,
        scale_milli: 1_500,
        primary: false,
    },
];

/// Quem move o mouse sobre a imagem.
struct Hand {
    room: Room,
    /// Pixels da janela em uma unidade do mouse.
    unit: f32,
    /// Tamanho da imagem, em 1/256 da unidade do mouse.
    size: [f64; 2],
    /// Quanto o mouse já andou desde o canto da imagem.
    moved: [i32; 2],
}

impl Hand {
    /// Leva a janela para um monitor com esta escala.
    fn rescale(&mut self, session: SessionKind, scale: f32) {
        self.room.resize(A, WINDOW.map(|side| side / scale), scale);
        // O Windows e o X11 contam o movimento do mouse em pixels, e o macOS e o Wayland, em pontos.
        self.unit = match session {
            SessionKind::MacAqua | SessionKind::Wayland => scale,
            _ => 1.0,
        };
    }

    /// Espera a imagem deste monitor chegar e o mouse valer nela, e o leva até o canto.
    fn find(&mut self, monitor: &Monitor, scale: f32) {
        let shape = monitor.width as f32 / monitor.height as f32;
        let mut size = [0.0; 2];
        self.room.until("a imagem do monitor", |room| {
            let Some(place) = room.picture(A, B) else {
                return false;
            };
            // Em pixels da janela, sempre inteiros.
            let sides = [place.width(), place.height()].map(|side| (side * scale).round());
            size = sides.map(f64::from);
            let same = (sides[0] - sides[1] * shape).abs() <= 1.0 + shape;
            same && !room[A].shows("O mouse espera")
        });
        self.size = size.map(|side| side / f64::from(self.unit) * 256.0);
        // O processo de entrada ouve o tamanho novo um instante depois da tela. Quando meia imagem de mouse leva
        // ao meio do monitor, ele já ouviu.
        let mut tries = 0;
        while !self.arrives(monitor, tries) {
            tries += 1;
            assert!(tries < 50, "o mouse não acompanha a imagem");
        }
    }

    /// Vai ao canto e de lá ao centro. Devolve se chegou.
    fn arrives(&mut self, monitor: &Monitor, tries: u32) -> bool {
        self.room.until("o canto da imagem", |room| {
            let there = off(room, monitor, [0.0, 0.0]) <= 1.0;
            if !there {
                room[A].computer.desk.motion(-FAR, -FAR);
            }
            there
        });
        // Movimentos seguidos se somam antes de o ponteiro parar na borda. Uma pessoa não bate nela e volta no
        // mesmo milésimo, e aqui também não.
        self.pause(5);
        self.moved = [0, 0];
        self.go([0.5, 0.5]);
        self.pause(20 + tries);
        off(&self.room, monitor, [0.5, 0.5]) <= 1.0
    }

    /// Algumas voltas das janelas.
    fn pause(&mut self, turns: u32) {
        for _ in 0..turns {
            self.room.turn();
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    /// Anda até este ponto da imagem, de 0 a 1 em cada direção, sem voltar ao canto.
    fn go(&mut self, to: [f64; 2]) {
        let goal = [0, 1].map(|n| (to[n] * self.size[n]).round() as i32);
        let [dx, dy] = [0, 1].map(|n| goal[n] - self.moved[n]);
        self.room[A].computer.desk.motion(dx, dy);
        self.moved = goal;
    }
}

/// Distância entre o ponteiro de lá e o pixel do monitor que aparece neste ponto da imagem, em pixels do monitor.
fn off(room: &Room, monitor: &Monitor, at: [f64; 2]) -> f64 {
    room[A].require_control();
    room[B].require_control();
    let (x, y) = room[B].computer.desk.cursor();
    let far = |cursor: i64, origin: i32, side: u32, at: f64| {
        // O centro do primeiro pixel fica meio pixel depois da borda.
        let pixel = (at * f64::from(side) - 0.5).max(0.0);
        (cursor as f64 / 256.0 - f64::from(origin) - pixel).abs()
    };
    far(x, monitor.x, monitor.width, at[0]).max(far(y, monitor.y, monitor.height, at[1]))
}

fn nine_points(session: SessionKind) {
    let mut room = Room::with(|[a, b]| {
        a.desk.pretend(session);
        b.desk.set_monitors(MONITORS.to_vec());
    });
    room.connect_with_image(A, B);
    room[B].computer.show(0);
    room.begin(A, B);
    let mut hand = Hand {
        room,
        unit: 1.0,
        size: [0.0; 2],
        moved: [0; 2],
    };
    for monitor in &MONITORS {
        // A pessoa de lá troca o monitor no meio do controle.
        hand.room[B].computer.show(monitor.index);
        for scale in SCALES {
            hand.rescale(session, scale);
            hand.find(monitor, scale);
            for (x, y) in ALONG.into_iter().flat_map(|x| ALONG.map(|y| (x, y))) {
                hand.go([x, y]);
                hand.room
                    .until("o ponto", |room| off(room, monitor, [x, y]) <= 1.0);
            }
        }
    }
}

// Cada prova mantém duas janelas e os dois agentes em tempo real. Uma
// sessão de cada vez, para a renderização das outras não atrasar os pulsos.
fn one_session(test: impl Fn()) {
    static DESK: Mutex<()> = Mutex::new(());
    let _desk = DESK.lock().unwrap_or_else(PoisonError::into_inner);
    steady(test);
}

#[test]
fn nove_pontos_com_o_mouse_em_pixels() {
    one_session(|| nine_points(SessionKind::X11));
}

#[test]
fn nove_pontos_com_o_mouse_em_pontos() {
    one_session(|| nine_points(SessionKind::MacAqua));
}

/// O ponteiro que se vê é o de lá, dentro da imagem. Mudar a janela daqui não o tira do lugar, e um clique cai onde
/// ele está.
#[test]
fn mudar_a_janela_nao_move_o_ponteiro_de_la() {
    one_session(|| {
        let mut room = Room::paired();
        room.connect_with_image(A, B);
        room[B].computer.show(0);
        room.begin(A, B);
        let monitor = &MONITORS[0];
        let mut hand = Hand {
            room,
            unit: 1.0,
            size: [0.0; 2],
            moved: [0; 2],
        };
        hand.rescale(SessionKind::X11, 1.0);
        hand.find(monitor, 1.0);
        hand.go([0.25, 0.75]);
        hand.room
            .until("o ponto", |room| off(room, monitor, [0.25, 0.75]) <= 1.0);
        let before = hand.room[B].computer.desk.cursor();
        for scale in SCALES {
            hand.rescale(SessionKind::X11, scale);
            let button = Held::Button(1);
            for phase in [Phase::Down, Phase::Up] {
                hand.room[A].computer.desk.hold(button, phase);
            }
            let mut seen = Vec::new();
            hand.room.until("o clique", |room| {
                seen.extend(room[B].computer.desk.seen());
                seen.len() == 2
            });
            assert_eq!(hand.room[B].computer.desk.cursor(), before);
        }
    });
}
