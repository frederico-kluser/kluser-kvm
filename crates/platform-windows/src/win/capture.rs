//! Captura de teclado e mouse de quem controla.
//!
//! Os ganchos veem cada evento antes dos aplicativos e podem consumi-lo. O movimento também sai do
//! gancho, e não do Raw Input: com outro programa em foco o Windows 11 junta as notícias do Raw Input
//! em cerca de 125 por segundo, enquanto o gancho é chamado a cada evento, em ordem com os cliques. O
//! deslocamento é a posição pretendida menos a do ponteiro, que está parado. Ele já traz a velocidade
//! e a aceleração escolhidas pela pessoa e não é limitado pelas bordas da tela.

use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use kkvm_input_map::button;
use kkvm_platform::{
    Capture, CaptureOptions, DeviceError, KeyUsage, Limitation, Phase, Purpose, ScrollUnit, Tap,
    TapState, Verdict,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_XBUTTONDOWN, WM_XBUTTONUP, XBUTTON1,
};

use super::pump::{Handler, KeyEvent, MouseEvent, Options, Pump};
use super::sys;
use crate::held::{Held, Slot, State};
use crate::keys::{LEFT_CONTROL, Seen, hotkey_vk};
use crate::pointer::Travel;

/// Espera máxima pela soltura do que ainda está pressionado ao desinstalar.
const TAIL: Duration = Duration::from_secs(2);

/// Entre a tecla de saída passar pelo gancho e o aviso do segundo caminho, em milissegundos.
const SAME_PRESS: u32 = 200;

/// Uma captura por processo: com duas, cada evento seria decidido duas vezes.
static TAKEN: AtomicBool = AtomicBool::new(false);

/// Direito à única captura do processo. Fica com a thread dos ganchos, e volta quando ela termina.
struct Turn;

impl Turn {
    fn take() -> Result<Self, DeviceError> {
        match TAKEN.swap(true, Ordering::AcqRel) {
            false => Ok(Self),
            true => Err(DeviceError::Busy),
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        TAKEN.store(false, Ordering::Release);
    }
}

/// O que a thread dos ganchos e quem comanda a captura enxergam.
struct Shared {
    held: Held,
    /// Se o destino ainda decide. Depois de falso, tudo o que é novo pertence a este computador.
    open: AtomicBool,
}

struct Running {
    _clock: Option<super::Clock>,
    pump: Pump,
    shared: Arc<Shared>,
}

/// Captura pelos ganchos de baixo nível.
#[derive(Default)]
pub struct HookCapture(Option<Running>);

#[cfg(test)]
impl HookCapture {
    /// A thread, para os ensaios de falha.
    pub fn pump(&self) -> &Pump {
        &self.0.as_ref().expect("captura em uso").pump
    }
}

impl Capture for HookCapture {
    fn start(&mut self, options: CaptureOptions, tap: Arc<dyn Tap>) -> Result<(), DeviceError> {
        // Sem um segundo caminho, a perda dos ganchos tiraria a saída da pessoa.
        let hotkey = hotkey_vk(options.exit_key, sys::vk_of).ok_or(DeviceError::Unsupported)?;
        let turn = Turn::take()?;
        let shared = Arc::new(Shared {
            held: Held::new(),
            open: AtomicBool::new(true),
        });
        // Os aplicativos já viram estes descerem.
        let keys = sys::held_keys().map(Slot::key);
        for slot in keys.chain(sys::held_buttons().map(Slot::button)) {
            shared.held.set(slot, State::Passed);
        }
        let control = options.purpose == Purpose::Control;
        let catcher = Catcher {
            tap,
            shared: Arc::clone(&shared),
            control,
            exit: options.exit_key,
            passed: Cell::new(None),
            travel: Cell::new(Travel::default()),
            _turn: turn,
        };
        let options = Options {
            mouse: control,
            hotkey: Some(hotkey),
        };
        self.0 = Some(Running {
            pump: Pump::start(options, Box::new(catcher))?,
            _clock: super::Clock::request(),
            shared,
        });
        Ok(())
    }

    fn is_neutral(&mut self) -> bool {
        let hidden = |running: &Running| running.shared.held.any_hidden();
        sys::receives_input()
            && !self.0.as_ref().is_some_and(hidden)
            && (0x01..=0xFE).all(|vk| !sys::is_down(vk))
    }

    fn release(&mut self) {
        if let Some(running) = &self.0 {
            running.shared.open.store(false, Ordering::Release);
            running.pump.release();
        }
    }

    fn stop(&mut self) {
        self.release();
        if let Some(mut running) = self.0.take() {
            running.pump.stop(TAIL);
        }
    }

    fn limitations(&self) -> Vec<Limitation> {
        limitations()
    }
}

impl Drop for HookCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

/// O que nenhuma captura por ganchos alcança.
pub fn limitations() -> Vec<Limitation> {
    let mut list = vec![
        Limitation::SecureSequences,
        Limitation::SystemShortcuts,
        Limitation::MediaKeys,
    ];
    if !sys::is_elevated() {
        list.push(Limitation::HigherPrivilege);
    }
    list
}

/// Leva os eventos dos ganchos ao destino.
struct Catcher {
    tap: Arc<dyn Tap>,
    shared: Arc<Shared>,
    control: bool,
    exit: KeyUsage,
    /// Última vez que o gancho viu a tecla de saída descer e a deixou passar.
    passed: Cell<Option<u32>>,
    travel: Cell<Travel>,
    _turn: Turn,
}

impl Catcher {
    fn is_open(&self) -> bool {
        self.shared.open.load(Ordering::Acquire)
    }

    /// Descida ou subida de uma tecla ou botão.
    fn edge(
        &self,
        slot: Slot,
        down: bool,
        time: u32,
        tell: impl FnOnce(Phase, Option<bool>) -> Verdict,
    ) -> Verdict {
        let (held, open) = (&self.shared.held, self.is_open());
        if down {
            held.press(slot, time, open, |repeat| tell(Phase::Down, repeat))
        } else {
            held.lift(slot, open, || tell(Phase::Up, Some(false)))
        }
    }

    /// Tecla que o sistema inventou em nome de `key`. O destino não a vê, mas ela tem de acompanhar o
    /// que está acontecendo, para que nenhum lado fique com um modificador pela metade.
    fn invented(&self, key: KeyUsage, event: &KeyEvent) -> Verdict {
        if key == LEFT_CONTROL {
            // Chega antes do AltGr. Um deslocamento nulo não move nada e revela se o destino está
            // consumindo.
            return self.edge(
                Slot::ALT_GR_CONTROL,
                event.down,
                event.time,
                |phase, _| match phase {
                    Phase::Down => self.tap.motion(0, 0),
                    Phase::Up => Verdict::Pass,
                },
            );
        }
        // O Shift que some em volta de uma tecla do bloco numérico segue o Shift verdadeiro.
        match self.shared.held.state(Slot::key(key)) {
            State::Hidden => Verdict::Swallow,
            _ => Verdict::Pass,
        }
    }
}

/// Eventos de mouse que o Windows cria a partir de um toque ou caneta na tela. Quem toca esta tela
/// está usando este computador.
fn is_touch(mark: usize) -> bool {
    mark & 0xFFFF_FF00 == 0xFF51_5700
}

impl Handler for Catcher {
    fn keyboard(&self, event: &KeyEvent) -> Verdict {
        let seen = event.seen();
        let verdict = match seen {
            _ if event.mark == sys::OWN => Verdict::Pass,
            Seen::Key(key) => self.edge(Slot::key(key), event.down, event.time, |phase, repeat| {
                self.tap.key(key, phase, repeat)
            }),
            Seen::Invented(key) => self.invented(key, event),
            Seen::Unknown => self.edge(
                Slot::native(event.vk()),
                event.down,
                event.time,
                |phase, repeat| match phase {
                    Phase::Down if repeat != Some(true) => self.tap.unmapped(),
                    _ => Verdict::Pass,
                },
            ),
        };
        if seen == Seen::Key(self.exit) && event.down && verdict == Verdict::Pass {
            self.passed.set(Some(event.time));
        }
        verdict
    }

    fn mouse(&self, event: &MouseEvent) -> Verdict {
        if event.mark == sys::OWN || is_touch(event.mark) {
            return Verdict::Pass;
        }
        let (button, down) = match event.message {
            WM_MOUSEMOVE => {
                let Some(cursor) = sys::cursor().filter(|_| self.is_open()) else {
                    return Verdict::Pass;
                };
                let mut travel = self.travel.get();
                let (dx, dy) = travel.step(event.at, cursor);
                self.travel.set(travel);
                return self.tap.motion(dx, dy);
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let turned = i32::from(event.data);
                let (dx, dy) = if event.message == WM_MOUSEWHEEL {
                    (0, turned)
                } else {
                    (turned, 0)
                };
                return if self.is_open() {
                    self.tap.scroll(dx, dy, ScrollUnit::Notch120)
                } else {
                    Verdict::Pass
                };
            }
            // Já na ordem que a pessoa escolheu para os botões: esquerdo aqui é o principal.
            WM_LBUTTONDOWN | WM_LBUTTONUP => (button::LEFT, event.message == WM_LBUTTONDOWN),
            WM_RBUTTONDOWN | WM_RBUTTONUP => (button::RIGHT, event.message == WM_RBUTTONDOWN),
            WM_MBUTTONDOWN | WM_MBUTTONUP => (button::MIDDLE, event.message == WM_MBUTTONDOWN),
            WM_XBUTTONDOWN | WM_XBUTTONUP => (
                if event.data == XBUTTON1 as i16 {
                    button::BACK
                } else {
                    button::FORWARD
                },
                event.message == WM_XBUTTONDOWN,
            ),
            _ => return Verdict::Pass,
        };
        self.edge(Slot::button(button), down, event.time, |phase, _| {
            self.tap.button(button, phase)
        })
    }

    fn device(&self, absolute: bool) {
        let mut travel = self.travel.get();
        travel.device(absolute);
        self.travel.set(travel);
    }

    fn hotkey(&self, time: u32) -> bool {
        let seen = |at| time.wrapping_sub(at) <= SAME_PRESS;
        if self.passed.take().is_some_and(seen) {
            // O gancho viu esta descida e a deixou passar.
            return false;
        }
        // No ensaio isto não vale como prova: o que se quer provar é o gancho.
        if self.control && self.is_open() {
            self.tap.key(self.exit, Phase::Down, Some(false));
            self.tap.key(self.exit, Phase::Up, Some(false));
        }
        true
    }

    fn ready(&self) {
        self.tap.state(TapState::Engaged);
    }

    fn late(&self, press: bool) {
        if press {
            self.shared.held.delivered();
        }
    }

    fn lost(&self, reason: DeviceError) {
        self.shared.open.store(false, Ordering::Release);
        if reason != DeviceError::Lost {
            // Longe dos ganchos, solturas podem ter acontecido sem que ninguém visse.
            self.shared.held.forget();
        }
        self.tap.state(TapState::Lost(reason));
    }

    fn busy(&self) -> bool {
        self.shared.held.any_hidden()
    }
}
