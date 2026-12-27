//! Aplica eventos na sessão deste computador.

use super::awake::Awake;
use super::caps::CapsLock;
use super::event::{self, Poster};
use super::{ffi, session, state};
use crate::inject::{Desk, Output};
use crate::keys::Modifiers;
use crate::pointer::Point;
use kkvm_platform::{InjectError, Monitor, order_monitors};
use objc2_app_kit::NSEvent;
use objc2_core_graphics::{
    CGDirectDisplayID, CGDisplayBounds, CGDisplayCopyDisplayMode, CGDisplayMirrorsDisplay,
    CGDisplayMode, CGError, CGEvent, CGGetActiveDisplayList, CGMainDisplayID,
};
use std::time::{Duration, Instant};

pub(crate) struct Mac {
    poster: Poster,
    caps: Option<CapsLock>,
    start: session::Moment,
    born: Instant,
    _awake: Awake,
}

impl Mac {
    pub(crate) fn new() -> Self {
        Self {
            poster: Poster::new(),
            caps: CapsLock::open(),
            start: session::Moment::now(),
            born: Instant::now(),
            _awake: Awake::new(),
        }
    }

    fn caps_on(&self) -> bool {
        self.caps.as_ref().and_then(CapsLock::get).unwrap_or(false)
    }
}

/// Intervalo configurado no sistema para o clique duplo.
pub(crate) fn double_click() -> Duration {
    seconds(NSEvent::doubleClickInterval())
}

fn seconds(value: f64) -> Duration {
    Duration::try_from_secs_f64(value).unwrap_or(Duration::MAX)
}

impl Desk for Mac {
    fn post(&mut self, output: Output, held: Modifiers) -> Result<(), InjectError> {
        let event = self.poster.create(output).ok_or(InjectError::Rejected)?;
        let created = CGEvent::flags(Some(&event)).0;
        self.poster
            .post(&event, held.compose(created, self.caps_on()));
        Ok(())
    }

    fn toggle_caps(&mut self) -> Result<(), InjectError> {
        let lock = self.caps.as_ref().ok_or(InjectError::Rejected)?;
        let on = lock.get().ok_or(InjectError::Rejected)?;
        if lock.set(!on) {
            Ok(())
        } else {
            Err(InjectError::Rejected)
        }
    }

    fn cursor(&mut self) -> Option<Point> {
        event::cursor()
    }

    fn monitors(&mut self) -> Vec<Monitor> {
        let mut ids = [0; 32];
        let mut count = 0;
        // SAFETY: a lista tem o tamanho informado.
        let status =
            unsafe { CGGetActiveDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut count) };
        if status != CGError::Success {
            return Vec::new();
        }
        let main = CGMainDisplayID();
        order_monitors(
            ids.iter()
                .take(count as usize)
                // Uma tela espelhada ocupa o mesmo lugar da original.
                .filter(|id| CGDisplayMirrorsDisplay(**id) == 0)
                .map(|id| monitor(*id, *id == main))
                .collect(),
        )
    }

    fn held(&mut self, code: u16) -> bool {
        state::key(code)
    }

    fn usable(&mut self) -> bool {
        // Sem Acessibilidade, o sistema descarta os eventos em silêncio.
        ffi::accessibility() && session::usable() && !self.start.interrupted()
    }

    fn repeat(&mut self) -> (Duration, Duration) {
        (
            seconds(NSEvent::keyRepeatDelay()),
            seconds(NSEvent::keyRepeatInterval()),
        )
    }

    fn now(&self) -> Duration {
        self.born.elapsed()
    }
}

/// Área em pontos, que é a unidade do ponteiro. `scale_milli` diz quantos pixels há em cada um.
fn monitor(id: CGDirectDisplayID, primary: bool) -> Monitor {
    let bounds = CGDisplayBounds(id);
    let mode = CGDisplayCopyDisplayMode(id);
    let points = CGDisplayMode::width(mode.as_deref()).max(1);
    let pixels = CGDisplayMode::pixel_width(mode.as_deref());
    Monitor {
        index: 0,
        x: bounds.origin.x as i32,
        y: bounds.origin.y as i32,
        width: bounds.size.width as u32,
        height: bounds.size.height as u32,
        scale_milli: if pixels == 0 {
            1_000
        } else {
            u32::try_from(pixels * 1_000 / points).unwrap_or(1_000)
        },
        primary,
    }
}
