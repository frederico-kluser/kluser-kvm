//! Teclado físico de quem recebe.
//!
//! O estado que o Windows informa mistura o dedo da pessoa com o que os programas aplicam. O gancho
//! separa os dois. Quem aplica entrada e quem vigia o uso local dividem um único gancho, porque cada
//! um a mais atrasa todas as teclas do computador.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use kkvm_platform::{DeviceError, KeyUsage, LocalSink, LocalWatch, Phase, Verdict};

use super::pump::{Handler, KeyEvent, Options, Pump};
use super::sys;
use crate::held::{Held, Slot, State};
use crate::keys::Seen;

/// Espera máxima, em segundo plano, pela soltura de uma tecla que o destino consumiu.
const TAIL: Duration = Duration::from_secs(2);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// O que a thread do gancho e as outras dividem.
struct Local {
    held: Held,
    lost: AtomicBool,
    /// Trocado só ao começar e ao parar, sem nada demorado com a trava na mão.
    sink: Mutex<Option<Arc<dyn LocalSink>>>,
}

impl Local {
    fn sink(&self) -> Option<Arc<dyn LocalSink>> {
        lock(&self.sink).clone()
    }
}

/// Gancho de teclado de quem recebe. Vive enquanto alguém o usa.
pub struct Observer {
    pump: Pump,
    local: Arc<Local>,
}

impl Observer {
    /// O observador em uso neste processo, ou um novo.
    pub fn shared() -> Result<Arc<Self>, DeviceError> {
        static CURRENT: Mutex<Weak<Observer>> = Mutex::new(Weak::new());
        let mut current = lock(&CURRENT);
        if let Some(observer) = current.upgrade()
            && !observer.is_lost()
        {
            return Ok(observer);
        }
        let observer = Arc::new(Self::open()?);
        *current = Arc::downgrade(&observer);
        Ok(observer)
    }

    fn open() -> Result<Self, DeviceError> {
        let local = Arc::new(Local {
            held: Held::new(),
            lost: AtomicBool::new(false),
            sink: Mutex::new(None),
        });
        // Pressionadas antes de começar: pode ser a pessoa ou um programa.
        for key in sys::held_keys() {
            local.held.set(Slot::key(key), State::Unknown);
        }
        let options = Options {
            mouse: false,
            hotkey: None,
        };
        let pump = Pump::start(options, Box::new(Physical(Arc::clone(&local))))?;
        Ok(Self { pump, local })
    }

    fn is_lost(&self) -> bool {
        self.local.lost.load(Ordering::Acquire)
    }

    /// Se a tecla está pressionada no teclado físico.
    pub fn is_held(&self, key: KeyUsage) -> Option<bool> {
        if self.is_lost() {
            return None;
        }
        match self.local.held.state(Slot::key(key)) {
            State::Up => Some(false),
            State::Unknown => None,
            State::Passed | State::Hidden | State::Delivered => Some(true),
        }
    }

    /// Se a entrada aplicada aqui chega à janela em primeiro plano, na prática.
    pub fn reaches_foreground(&self) -> bool {
        !self.is_lost() && self.pump.reaches_foreground()
    }

    /// Remove o gancho sem avisar ninguém.
    #[cfg(test)]
    pub fn sabotage(&self) {
        self.pump.sabotage(super::pump::KEYBOARD);
    }
}

impl Drop for Observer {
    fn drop(&mut self) {
        self.pump.leave(TAIL);
    }
}

/// Leva as teclas físicas ao destino.
struct Physical(Arc<Local>);

/// Se foi um dedo.
#[cfg(not(test))]
fn is_physical(event: &KeyEvent) -> bool {
    !event.injected
}

/// Os ensaios não têm teclado: lá, uma marca própria faz o papel do dedo.
#[cfg(test)]
fn is_physical(event: &KeyEvent) -> bool {
    !event.injected || event.mark == super::tests::FINGER
}

impl Handler for Physical {
    fn keyboard(&self, event: &KeyEvent) -> Verdict {
        if !is_physical(event) {
            return Verdict::Pass;
        }
        let Seen::Key(key) = event.seen() else {
            return Verdict::Pass;
        };
        let (held, slot, sink) = (&self.0.held, Slot::key(key), self.0.sink());
        let tell = |phase| match &sink {
            Some(sink) => sink.key(key, phase),
            None => Verdict::Pass,
        };
        if event.down {
            held.press(slot, event.time, sink.is_some(), |repeat| {
                // O destino só precisa saber de transições.
                if repeat == Some(true) {
                    Verdict::Pass
                } else {
                    tell(Phase::Down)
                }
            })
        } else if held.state(slot) == State::Up {
            // Depois de uma tecla aplicada no bloco numérico com Shift, o Windows entrega a soltura
            // sem dizer que veio de um programa. Ninguém a pressionou aqui.
            Verdict::Pass
        } else {
            held.lift(slot, sink.is_some(), || tell(Phase::Up))
        }
    }

    fn late(&self, press: bool) {
        if press {
            self.0.held.delivered();
        }
    }

    fn lost(&self, _: DeviceError) {
        // Sem o gancho, a parada física deixou de funcionar. O controle não pode continuar.
        self.0.lost.store(true, Ordering::Release);
        self.0.held.forget();
        if let Some(sink) = self.0.sink() {
            sink.session_changed();
        }
    }

    fn busy(&self) -> bool {
        self.0.held.any_hidden()
    }
}

/// Observação local entregue a quem recebe.
#[derive(Default)]
pub struct KeyboardWatch(Option<Arc<Observer>>);

impl LocalWatch for KeyboardWatch {
    fn start(&mut self, sink: Arc<dyn LocalSink>) -> Result<(), DeviceError> {
        self.stop();
        let observer = Observer::shared()?;
        {
            let mut slot = lock(&observer.local.sink);
            if slot.is_some() {
                return Err(DeviceError::Busy);
            }
            *slot = Some(sink);
        }
        let lost = observer.is_lost();
        self.0 = Some(observer);
        if lost {
            // Caiu antes de haver a quem avisar.
            self.stop();
            return Err(DeviceError::Lost);
        }
        Ok(())
    }

    fn stop(&mut self) {
        if let Some(observer) = self.0.take() {
            let sink = lock(&observer.local.sink).take();
            drop(sink);
        }
    }
}

impl Drop for KeyboardWatch {
    fn drop(&mut self) {
        self.stop();
    }
}
