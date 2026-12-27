//! Captura do teclado e do mouse de quem controla.

use super::caps::CapsLock;
use super::event::{KEYS, POINTER, Poster};
use super::hotkey::HotKey;
use super::tap::{Ear, Line, Tap};
use super::{awake::Awake, ffi, session, state};
use crate::capture::{Grip, Input, Interpreter};
use crate::diagnosis::{CONTROL_LIMITS, Memory};
use kkvm_input_map::{MacKey, to_mac};
use kkvm_platform::{CaptureOptions, DeviceError, Limitation, Phase, Purpose, TapState, Verdict};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

pub(crate) struct Capture {
    memory: Arc<Memory>,
    running: Option<Running>,
}

struct Running {
    local: Arc<Local>,
    tap: Tap<Grabber>,
    _awake: Awake,
}

/// O que volta para a pessoa assim que o controle acaba, de qualquer thread e uma vez só.
struct Local {
    grip: Arc<Grip<Poster>>,
    /// Caps Lock antes do controle. O teclado troca a trava mesmo com o evento engolido.
    caps: Mutex<Option<bool>>,
    hotkey: Mutex<Option<HotKey>>,
}

fn take<T>(slot: &Mutex<Option<T>>) -> Option<T> {
    slot.lock().unwrap_or_else(PoisonError::into_inner).take()
}

impl Local {
    fn release(&self) {
        self.grip.release();
        if let Some(before) = take(&self.caps)
            && let Some(lock) = CapsLock::open()
            && lock.get().is_some_and(|now| now != before)
        {
            lock.set(before);
        }
        // Daqui em diante a tecla de saída volta a ser uma tecla comum.
        drop(take(&self.hotkey));
    }
}

/// Vive na thread do tap.
struct Grabber {
    interpreter: Interpreter<Poster>,
    tap: Arc<dyn kkvm_platform::Tap>,
    local: Arc<Local>,
}

impl Ear for Grabber {
    const SECURE_INPUT_ENDS: bool = true;

    fn engaged(&mut self) {
        self.tap.state(TapState::Engaged);
    }

    fn hear(&mut self, input: Input, now: Duration) -> Verdict {
        self.interpreter.handle(input, now)
    }

    fn lost(&mut self, reason: DeviceError) {
        self.local.release();
        self.tap.state(TapState::Lost(reason));
        self.interpreter.hotkey_gone();
    }
}

impl Capture {
    pub(crate) fn new(memory: Arc<Memory>) -> Self {
        Self {
            memory,
            running: None,
        }
    }
}

/// O atalho disparou. Se o tap não viu a tecla, ele não está cobrindo o teclado.
fn on_hotkey(line: &Arc<Line<Grabber>>, phase: Phase) {
    let now = line.now();
    let same = Arc::clone(line);
    line.tell(move |ear| {
        if ear.interpreter.hotkey(phase, now) {
            same.cut(if ffi::secure_input() {
                DeviceError::Busy
            } else {
                DeviceError::Partial
            });
        }
    });
}

impl kkvm_platform::Capture for Capture {
    fn start(
        &mut self,
        options: CaptureOptions,
        tap: Arc<dyn kkvm_platform::Tap>,
    ) -> Result<(), DeviceError> {
        self.stop();
        if !session::usable() {
            return Err(DeviceError::SessionChanged);
        }
        if !ffi::accessibility() {
            return Err(DeviceError::Permission);
        }
        // Com um campo de senha em foco, o teclado não chega ao tap.
        if ffi::secure_input() {
            return Err(DeviceError::Busy);
        }
        let control = options.purpose == Purpose::Control;
        let line = Line::new(Arc::clone(&self.memory));
        // Teclas de mídia e modificadores sozinhos não existem como atalho global.
        let hotkey = match to_mac(options.exit_key) {
            Some(MacKey::Virtual(code)) if !options.exit_key.is_modifier() => {
                let line = Arc::clone(&line);
                Some(HotKey::register(code, move |phase| {
                    on_hotkey(&line, phase)
                })?)
            }
            Some(_) => None,
            None => return Err(DeviceError::Unsupported),
        };
        let caps = control.then(|| CapsLock::open()?.get()).flatten();
        let local = Arc::new(Local {
            grip: Arc::new(Grip::new(Poster::new())),
            caps: Mutex::new(caps),
            hotkey: Mutex::new(hotkey),
        });
        let ear = Grabber {
            interpreter: Interpreter::new(options, Arc::clone(&tap), Arc::clone(&local.grip)),
            tap,
            local: Arc::clone(&local),
        };
        let mask = if control { KEYS | POINTER } else { KEYS };
        let hand_back = {
            let local = Arc::clone(&local);
            move || local.release()
        };
        let opened = Tap::open(line, ear, mask, hand_back);
        if opened.is_err() {
            local.release();
        }
        self.running = Some(Running {
            tap: opened?,
            local,
            _awake: Awake::new(),
        });
        Ok(())
    }

    fn is_neutral(&mut self) -> bool {
        state::neutral()
    }

    fn release(&mut self) {
        if let Some(running) = &self.running {
            running.local.release();
            running.tap.line().tell(|ear| ear.interpreter.hotkey_gone());
        }
    }

    fn stop(&mut self) {
        self.release();
        self.running = None;
    }

    fn limitations(&self) -> Vec<Limitation> {
        CONTROL_LIMITS.to_vec()
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        kkvm_platform::Capture::stop(self);
    }
}
