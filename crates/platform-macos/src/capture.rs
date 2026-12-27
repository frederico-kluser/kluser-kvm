//! Traduz os eventos do tap para o contrato e segura o cursor. Sem chamadas ao sistema.

use crate::exit_key::ExitPaths;
use crate::keys::{CAPS_CODE, Key, KeyEvent, flags};
use crate::pointer::{Hold, Point};
use crate::wheel::Wheel;
use kkvm_input_map::button;
use kkvm_platform::{CaptureOptions, Phase, Purpose, Tap, Verdict};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// Evento do sistema já traduzido para números.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Input {
    Key(KeyEvent),
    /// Botão na numeração do macOS, que começa em zero.
    Button {
        number: i64,
        phase: Phase,
    },
    /// Deslocamento informado pelo sistema, em pontos, e aonde ele levaria o cursor.
    Motion {
        delta: Point,
        at: Point,
    },
    Wheel(Wheel),
    /// Aviso que acompanha cada clique (evento do sistema de subtipo 7).
    ButtonEcho,
    /// O que não é da nossa conta.
    Other,
}

/// O cursor deste computador.
pub(crate) trait Cursor {
    fn position(&self) -> Option<Point>;
    /// Põe o cursor em um ponto, com um evento marcado como nosso.
    fn place(&self, at: Point);
}

/// O que o controle muda neste computador e precisa voltar: o cursor e a trava de Caps Lock. É
/// dividido entre a thread do tap e quem solta.
#[derive(Debug)]
pub(crate) struct Grip<C> {
    cursor: C,
    state: Mutex<Grasp>,
}

#[derive(Debug, Default)]
struct Grasp {
    hold: Hold,
    released: bool,
    /// Como a pessoa deixou a trava. O teclado a troca mesmo com o evento engolido.
    caps: Option<bool>,
}

impl<C: Cursor> Grip<C> {
    pub(crate) fn new(cursor: C, caps: Option<bool>) -> Self {
        Self {
            cursor,
            state: Mutex::new(Grasp {
                caps,
                ..Grasp::default()
            }),
        }
    }

    /// Solta agora e não prende mais, mesmo com um movimento em trânsito na outra thread. Devolve,
    /// uma vez só, como a trava de Caps Lock deve ficar.
    pub(crate) fn release(&self) -> Option<bool> {
        let mut state = self.state();
        state.released = true;
        self.put_back(&mut state);
        state.caps.take()
    }

    /// A trava mudou fora do controle: a troca é da pessoa.
    fn caps_changed(&self, on: bool) {
        if let Some(caps) = &mut self.state().caps {
            *caps = on;
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, Grasp> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn travel(&self, delta: Point, at: Point) -> Point {
        let cursor = || self.cursor.position();
        self.state().hold.travel(delta, at, cursor)
    }

    fn keep(&self) {
        let mut state = self.state();
        if !state.released
            && let Some(cursor) = self.cursor.position()
            && let Some(anchor) = state.hold.keep(cursor)
        {
            self.cursor.place(anchor);
        }
    }

    fn free(&self) {
        self.put_back(&mut self.state());
    }

    /// Enquanto o movimento é engolido, a posição que o sistema guarda para o mouse continua
    /// andando, e o cursor saltaria para ela. Só um evento que muda de lugar a corrige, por isso são
    /// dois.
    fn put_back(&self, state: &mut Grasp) {
        if let Some(anchor) = state.hold.free() {
            self.cursor.place(Point {
                x: anchor.x + 1.0,
                ..anchor
            });
            self.cursor.place(anchor);
        }
    }
}

/// Uma captura em andamento. Vive na thread do tap.
pub(crate) struct Interpreter<C> {
    tap: Arc<dyn Tap>,
    grip: Arc<Grip<C>>,
    options: CaptureOptions,
    exit: ExitPaths,
    button: Verdict,
}

impl<C: Cursor> Interpreter<C> {
    pub(crate) fn new(options: CaptureOptions, tap: Arc<dyn Tap>, grip: Arc<Grip<C>>) -> Self {
        Self {
            tap,
            grip,
            options,
            exit: ExitPaths::default(),
            button: Verdict::Pass,
        }
    }

    /// Entrega um evento e diz se ele deve ser consumido.
    pub(crate) fn handle(&mut self, input: Input, now: Duration) -> Verdict {
        match input {
            Input::Key(event) => {
                let key = event.decode();
                if let Key::Edge {
                    key,
                    phase: Phase::Down,
                    ..
                } = key
                    && key == self.options.exit_key
                {
                    self.exit.tap_saw(now);
                }
                let verdict = key.deliver(&*self.tap);
                if let KeyEvent::Flags {
                    code: CAPS_CODE,
                    flags,
                } = event
                    && verdict == Verdict::Pass
                {
                    self.grip.caps_changed(flags & flags::CAPS != 0);
                }
                verdict
            }
            Input::Button { number, phase } => {
                let button = u32::try_from(number).ok().and_then(button::from_mac);
                self.button = match button {
                    Some(button) => self.tap.button(button, phase),
                    None => self.tap.unmapped(),
                };
                self.button
            }
            Input::Motion { delta, at } => {
                let travel = self.grip.travel(delta, at);
                let verdict = self.tap.motion(fixed(travel.x), fixed(travel.y));
                match verdict {
                    Verdict::Swallow => self.grip.keep(),
                    Verdict::Pass => self.grip.free(),
                }
                verdict
            }
            Input::Wheel(wheel) => {
                let (dx, dy, unit) = wheel.captured();
                self.tap.scroll(dx, dy, unit)
            }
            Input::ButtonEcho => self.button,
            Input::Other => Verdict::Pass,
        }
    }

    /// O atalho global da tecla de saída disparou. `true` quando o tap deveria ter visto a tecla e
    /// não viu: a captura está incompleta.
    pub(crate) fn hotkey(&mut self, phase: Phase, now: Duration) -> bool {
        if !self.exit.hotkey(phase, now) {
            return false;
        }
        // No ensaio, a descida basta para a pessoa ver que a tecla chegou. A subida comprovaria uma
        // captura que não vê o teclado.
        if phase == Phase::Down || self.options.purpose == Purpose::Control {
            self.deliver_exit(phase);
        }
        phase == Phase::Down
    }

    /// A partir daqui o atalho não dispara mais. Uma saída entregue por ele não pode ficar sem a
    /// subida, ou a guarda esperaria por ela até o limite.
    pub(crate) fn hotkey_gone(&mut self) {
        if self.exit.take_pending() && self.options.purpose == Purpose::Control {
            self.deliver_exit(Phase::Up);
        }
    }

    fn deliver_exit(&self, phase: Phase) {
        self.tap.key(self.options.exit_key, phase, Some(false));
    }
}

/// Pontos para 1/256 de pixel.
fn fixed(points: f64) -> i32 {
    (points * 256.0).round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use kkvm_guard::{Captured, ExitCause, Gate, GateReader, Mode, Rehearsal};
    use kkvm_platform::KeyUsage;

    const F8: KeyUsage = KeyUsage::keyboard(0x41);
    const F8_CODE: u16 = 0x64;
    const A: KeyUsage = KeyUsage::keyboard(0x04);

    #[derive(Default)]
    struct FakeCursor {
        at: Mutex<Point>,
        placed: Mutex<Vec<f64>>,
    }

    impl Cursor for FakeCursor {
        fn position(&self) -> Option<Point> {
            Some(*self.at.lock().unwrap())
        }
        fn place(&self, at: Point) {
            *self.at.lock().unwrap() = at;
            self.placed.lock().unwrap().push(at.x);
        }
    }

    struct Bench {
        gate: Arc<Gate>,
        reader: GateReader,
        grip: Arc<Grip<FakeCursor>>,
        input: Interpreter<FakeCursor>,
        now: Duration,
    }

    impl Bench {
        fn new(purpose: Purpose) -> Self {
            let (gate, reader) = Gate::new(F8);
            match purpose {
                Purpose::Rehearsal => assert!(gate.rehearse()),
                Purpose::Control => {
                    gate.accept_proof();
                    assert!(gate.engage());
                }
            }
            let grip = Arc::new(Grip::new(FakeCursor::default(), Some(false)));
            let options = CaptureOptions {
                purpose,
                exit_key: F8,
            };
            Self {
                input: Interpreter::new(options, Arc::clone(&gate) as _, Arc::clone(&grip)),
                gate,
                reader,
                grip,
                now: Duration::ZERO,
            }
        }

        fn feed(&mut self, input: Input) -> Verdict {
            self.now += Duration::from_millis(1);
            self.input.handle(input, self.now)
        }

        fn key(&mut self, code: u16, phase: Phase) -> Verdict {
            self.feed(Input::Key(match phase {
                Phase::Down => KeyEvent::Down {
                    code,
                    repeat: false,
                },
                Phase::Up => KeyEvent::Up { code },
            }))
        }

        fn move_cursor(&self, x: f64) {
            *self.grip.cursor.at.lock().unwrap() = Point { x, y: 9.0 };
        }

        fn placed(&self) -> Vec<f64> {
            self.grip.cursor.placed.lock().unwrap().clone()
        }

        fn captured(&mut self) -> Vec<Captured> {
            let mut all = Vec::new();
            self.reader.drain(&mut |c| all.push(c));
            all
        }
    }

    #[test]
    fn no_controle_tudo_e_engolido_e_a_saida_devolve_na_hora() {
        let mut b = Bench::new(Purpose::Control);
        assert_eq!(b.key(0x00, Phase::Down), Verdict::Swallow);
        assert_eq!(b.key(0x00, Phase::Up), Verdict::Swallow);
        let keys: Vec<_> = b
            .captured()
            .into_iter()
            .map(|c| match c {
                Captured::Key { key, phase, .. } => (key, phase),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(keys, [(A, Phase::Down), (A, Phase::Up)]);
        assert_eq!(b.key(F8_CODE, Phase::Down), Verdict::Swallow);
        assert_eq!(b.gate.exit_cause(), Some(ExitCause::ExitKey));
        assert_eq!(b.key(0x00, Phase::Down), Verdict::Pass);
        assert_eq!(b.key(F8_CODE, Phase::Up), Verdict::Swallow);
        assert!(b.gate.tail_finished());
    }

    /// Movimento de `dx` pontos a partir de `from`.
    fn motion(from: f64, dx: f64) -> Input {
        Input::Motion {
            delta: Point { x: dx, y: 0.0 },
            at: Point {
                x: from + dx,
                y: 9.0,
            },
        }
    }

    #[test]
    fn o_cursor_fica_parado_no_controle_e_volta_uma_vez_ao_sair() {
        let mut b = Bench::new(Purpose::Control);
        b.move_cursor(40.0);
        assert_eq!(b.feed(motion(40.0, 5.0)), Verdict::Swallow);
        // Pior caso: o cursor andou mesmo com o evento engolido, e o delta seguinte traz o salto.
        b.move_cursor(47.0);
        b.feed(motion(45.0, 5.0));
        assert_eq!(b.placed(), [40.0]);
        b.feed(motion(40.0, 5.0 - 7.0));
        let Some(Captured::Motion(total)) = b.captured().pop() else {
            panic!("sem movimento");
        };
        assert_eq!((total.x, total.y), (3 * 5 * 256, 0));
        b.key(F8_CODE, Phase::Down);
        assert_eq!(b.feed(motion(40.0, 5.0)), Verdict::Pass);
        assert_eq!(b.feed(motion(45.0, 5.0)), Verdict::Pass);
        assert_eq!(b.placed(), [40.0, 41.0, 40.0]);
    }

    #[test]
    fn depois_de_soltar_um_movimento_em_transito_nao_prende_de_novo() {
        let mut b = Bench::new(Purpose::Control);
        b.feed(motion(0.0, 5.0));
        b.grip.release();
        b.grip.release();
        assert_eq!(b.placed().len(), 2);
        // A guarda ainda não soube, então o veredito continua sendo engolir.
        b.move_cursor(900.0);
        assert_eq!(b.feed(motion(900.0, 5.0)), Verdict::Swallow);
        assert_eq!(b.placed().len(), 2);
    }

    #[test]
    fn caps_lock_volta_ao_que_a_pessoa_deixou() {
        let toggle = |on| {
            Input::Key(KeyEvent::Flags {
                code: CAPS_CODE,
                flags: if on { flags::CAPS } else { 0 },
            })
        };
        let mut b = Bench::new(Purpose::Control);
        assert_eq!(b.feed(toggle(true)), Verdict::Swallow);
        assert_eq!(b.grip.release(), Some(false), "a troca foi para o outro");
        assert_eq!(b.grip.release(), None);

        let mut b = Bench::new(Purpose::Control);
        b.key(F8_CODE, Phase::Down);
        assert_eq!(b.feed(toggle(true)), Verdict::Pass);
        assert_eq!(b.grip.release(), Some(true), "a troca foi daqui");
        b.feed(toggle(false));
        assert_eq!(b.grip.release(), None);
    }

    #[test]
    fn com_o_tap_cego_a_saida_funciona_pelo_atalho() {
        let mut b = Bench::new(Purpose::Control);
        assert!(b.input.hotkey(Phase::Down, b.now), "captura incompleta");
        assert_eq!(b.gate.exit_cause(), Some(ExitCause::ExitKey));
        assert!(!b.gate.tail_finished());
        // Soltar remove o atalho antes de a tecla subir.
        b.input.hotkey_gone();
        b.input.hotkey_gone();
        assert!(b.gate.tail_finished());
    }

    #[test]
    fn a_tecla_que_o_tap_viu_nao_chega_de_novo_pelo_atalho() {
        let mut b = Bench::new(Purpose::Control);
        b.gate.disengage(ExitCause::Requested);
        b.gate.reset();
        // Com a guarda ociosa o tap deixa passar, e então o atalho dispara.
        assert_eq!(b.key(F8_CODE, Phase::Down), Verdict::Pass);
        assert!(!b.input.hotkey(Phase::Down, b.now));
        assert_eq!(b.key(F8_CODE, Phase::Up), Verdict::Pass);
        assert!(!b.input.hotkey(Phase::Up, b.now));
    }

    #[test]
    fn o_ensaio_so_comprova_pelo_tap() {
        let mut b = Bench::new(Purpose::Rehearsal);
        assert!(b.input.hotkey(Phase::Down, b.now));
        assert!(!b.input.hotkey(Phase::Up, b.now));
        b.input.hotkey_gone();
        assert_eq!(b.gate.rehearsal(), Rehearsal::Pressed);
        assert_eq!(b.key(0x00, Phase::Down), Verdict::Pass);

        let mut b = Bench::new(Purpose::Rehearsal);
        assert_eq!(b.key(F8_CODE, Phase::Down), Verdict::Swallow);
        assert_eq!(b.key(F8_CODE, Phase::Up), Verdict::Swallow);
        assert_eq!(b.gate.rehearsal(), Rehearsal::Proven);
        assert_eq!(b.gate.mode(), Mode::Rehearsal);
    }

    #[test]
    fn botoes_seguem_a_numeracao_hid_e_o_aviso_segue_o_clique() {
        let mut b = Bench::new(Purpose::Control);
        for (number, expected) in [(0, button::LEFT), (1, button::RIGHT), (2, button::MIDDLE)] {
            let down = Input::Button {
                number,
                phase: Phase::Down,
            };
            assert_eq!(b.feed(down), Verdict::Swallow);
            assert_eq!(b.feed(Input::ButtonEcho), Verdict::Swallow);
            let Some(Captured::Button { button, .. }) = b.captured().pop() else {
                panic!("sem botão");
            };
            assert_eq!(button, expected);
        }
        for number in [-1, 16, 31] {
            b.feed(Input::Button {
                number,
                phase: Phase::Down,
            });
        }
        assert_eq!(b.gate.unmapped_count(), 3);
        assert!(b.captured().is_empty());
        b.key(F8_CODE, Phase::Down);
        let click = Input::Button {
            number: 4,
            phase: Phase::Down,
        };
        assert_eq!(b.feed(click), Verdict::Pass);
        assert_eq!(b.feed(Input::ButtonEcho), Verdict::Pass);
        assert_eq!(b.feed(Input::Other), Verdict::Pass);
    }
}
