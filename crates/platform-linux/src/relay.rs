//! Entrada retida pelo compositor, em códigos do evdev, entregue ao [`Tap`].

use std::sync::Arc;

use kkvm_input_map::{button, from_evdev};
use kkvm_platform::{KeyUsage, Phase, ScrollUnit, Tap, TapState, Verdict};

use crate::units::Fraction;

const SUBPIXEL: f64 = kkvm_wire::SUBPIXEL as f64;

/// Tradutor de uma captura. Lembra o que desceu: é assim que reconhece a repetição, que chega como
/// uma nova descida, e sabe o que ainda falta soltar no fim.
pub struct Relay {
    tap: Arc<dyn Tap>,
    held: Vec<Held>,
    motion: [Fraction; 2],
    scroll: [Fraction; 2],
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Held {
    Key(KeyUsage),
    Button(u8),
    Unmapped(u32),
}

impl Relay {
    /// Começa sem nada pressionado.
    pub fn new(tap: Arc<dyn Tap>) -> Self {
        Self {
            tap,
            held: Vec::new(),
            motion: Default::default(),
            scroll: Default::default(),
        }
    }

    /// Tecla.
    pub fn key(&mut self, code: u32, phase: Phase) -> Verdict {
        let key = u16::try_from(code).ok().and_then(from_evdev);
        self.press(key.map_or(Held::Unmapped(code), Held::Key), phase)
    }

    /// Botão do mouse.
    pub fn button(&mut self, code: u32, phase: Phase) -> Verdict {
        let button = button::from_evdev(code);
        self.press(button.map_or(Held::Unmapped(code), Held::Button), phase)
    }

    /// Deslocamento em pixels lógicos.
    pub fn motion(&mut self, dx: f32, dy: f32) -> Verdict {
        match take(&mut self.motion, dx, dy) {
            (0, 0) => Verdict::Swallow,
            (dx, dy) => self.tap.motion(dx, dy),
        }
    }

    /// Rolagem contínua em pixels lógicos. No compositor, positivo é para baixo.
    pub fn scroll(&mut self, dx: f32, dy: f32) -> Verdict {
        match take(&mut self.scroll, dx, -dy) {
            (0, 0) => Verdict::Swallow,
            (dx, dy) => self.tap.scroll(dx, dy, ScrollUnit::Subpixel),
        }
    }

    /// Rolagem por entalhes de 120. No compositor, positivo é para baixo.
    pub fn notches(&mut self, dx: i32, dy: i32) -> Verdict {
        match (dx, dy.saturating_neg()) {
            (0, 0) => Verdict::Swallow,
            (dx, dy) => self.tap.scroll(dx, dy, ScrollUnit::Notch120),
        }
    }

    /// Captura ativa.
    pub fn engaged(&self) {
        self.tap.state(TapState::Engaged);
    }

    /// Conta o fim da captura, se quem usa ainda não sabe, e solta o que estava pressionado: as
    /// solturas de verdade já acontecem do lado de cá e não chegam mais.
    pub fn finish(&mut self, state: Option<TapState>) {
        if let Some(state) = state {
            self.tap.state(state);
        }
        while let Some(held) = self.held.pop() {
            match held {
                Held::Key(key) => {
                    self.tap.key(key, Phase::Up, Some(false));
                }
                Held::Button(button) => {
                    self.tap.button(button, Phase::Up);
                }
                Held::Unmapped(_) => {}
            }
        }
    }

    fn press(&mut self, what: Held, phase: Phase) -> Verdict {
        let again = phase == Phase::Down && self.held.contains(&what);
        match phase {
            Phase::Down if !again => self.held.push(what),
            Phase::Down => {}
            Phase::Up => self.held.retain(|held| *held != what),
        }
        match what {
            Held::Key(key) => self.tap.key(key, phase, Some(again)),
            Held::Button(button) if !again => self.tap.button(button, phase),
            Held::Unmapped(_) if !again && phase == Phase::Down => self.tap.unmapped(),
            _ => Verdict::Swallow,
        }
    }
}

fn take(rest: &mut [Fraction; 2], dx: f32, dy: f32) -> (i32, i32) {
    (
        rest[0].take(f64::from(dx) * SUBPIXEL),
        rest[1].take(f64::from(dy) * SUBPIXEL),
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    const KEY_A: u32 = 30;
    const KEY_LEFTSHIFT: u32 = 42;
    const BTN_LEFT: u32 = 0x110;
    const BTN_RIGHT: u32 = 0x111;
    /// `BTN_JOYSTICK`, fora do mapa.
    const UNKNOWN: u32 = 0x120;
    const A: KeyUsage = KeyUsage::keyboard(0x04);
    const SHIFT: KeyUsage = KeyUsage::keyboard(0xE1);

    #[derive(Debug, PartialEq)]
    enum Seen {
        Key(KeyUsage, Phase, Option<bool>),
        Button(u8, Phase),
        Motion(i32, i32),
        Scroll(i32, i32, ScrollUnit),
        Unmapped,
        State(TapState),
    }

    #[derive(Default)]
    struct Log(Mutex<Vec<Seen>>);

    impl Log {
        fn note(&self, seen: Seen) -> Verdict {
            self.0.lock().unwrap().push(seen);
            Verdict::Swallow
        }
        fn drain(&self) -> Vec<Seen> {
            std::mem::take(&mut *self.0.lock().unwrap())
        }
    }

    impl Tap for Log {
        fn key(&self, key: KeyUsage, phase: Phase, repeat: Option<bool>) -> Verdict {
            self.note(Seen::Key(key, phase, repeat))
        }
        fn button(&self, button: u8, phase: Phase) -> Verdict {
            self.note(Seen::Button(button, phase))
        }
        fn motion(&self, dx: i32, dy: i32) -> Verdict {
            self.note(Seen::Motion(dx, dy))
        }
        fn scroll(&self, dx: i32, dy: i32, unit: ScrollUnit) -> Verdict {
            self.note(Seen::Scroll(dx, dy, unit))
        }
        fn unmapped(&self) -> Verdict {
            self.note(Seen::Unmapped)
        }
        fn state(&self, state: TapState) {
            self.note(Seen::State(state));
        }
    }

    fn relay() -> (Relay, Arc<Log>) {
        let log = Arc::new(Log::default());
        (Relay::new(log.clone()), log)
    }

    #[test]
    fn repeticao_chega_marcada_e_so_uma_vez_para_o_desconhecido() {
        let (mut relay, log) = relay();
        for phase in [Phase::Down, Phase::Down, Phase::Up, Phase::Down] {
            relay.key(KEY_A, phase);
        }
        assert_eq!(
            log.drain(),
            [
                Seen::Key(A, Phase::Down, Some(false)),
                Seen::Key(A, Phase::Down, Some(true)),
                Seen::Key(A, Phase::Up, Some(false)),
                Seen::Key(A, Phase::Down, Some(false)),
            ]
        );
        for phase in [Phase::Down, Phase::Down, Phase::Up] {
            relay.key(UNKNOWN, phase);
        }
        assert_eq!(log.drain(), [Seen::Unmapped]);
    }

    #[test]
    fn fim_solta_na_ordem_inversa_depois_do_aviso() {
        let (mut relay, log) = relay();
        relay.key(KEY_LEFTSHIFT, Phase::Down);
        relay.key(KEY_A, Phase::Down);
        relay.key(KEY_A, Phase::Up);
        relay.button(BTN_LEFT, Phase::Down);
        relay.button(BTN_RIGHT, Phase::Down);
        relay.button(BTN_RIGHT, Phase::Up);
        relay.key(UNKNOWN, Phase::Down);
        log.drain();
        relay.finish(Some(TapState::Disengaged));
        assert_eq!(
            log.drain(),
            [
                Seen::State(TapState::Disengaged),
                Seen::Button(1, Phase::Up),
                Seen::Key(SHIFT, Phase::Up, Some(false)),
            ]
        );
        relay.finish(None);
        assert!(log.drain().is_empty(), "nada é solto duas vezes");
    }

    #[test]
    fn deslocamentos_pequenos_se_acumulam() {
        let (mut relay, log) = relay();
        relay.motion(1.5, -2.0);
        for _ in 0..4 {
            relay.motion(1.0 / 1_024.0, 0.0);
        }
        relay.motion(0.0, 0.0);
        assert_eq!(log.drain(), [Seen::Motion(384, -512), Seen::Motion(1, 0)]);
    }

    #[test]
    fn rolagem_positiva_passa_a_ser_para_cima() {
        let (mut relay, log) = relay();
        relay.notches(0, 120);
        relay.notches(-120, 0);
        relay.notches(0, 0);
        relay.scroll(2.0, 15.0);
        assert_eq!(
            log.drain(),
            [
                Seen::Scroll(0, -120, ScrollUnit::Notch120),
                Seen::Scroll(-120, 0, ScrollUnit::Notch120),
                Seen::Scroll(512, -3_840, ScrollUnit::Subpixel),
            ]
        );
    }
}
