//! Aplicação de teclado e mouse em quem recebe.
//!
//! `SendInput` devolve quantos eventos aceitou, e só. Quando a janela em primeiro plano tem mais
//! privilégio, ele aceita tudo e o Windows descarta em silêncio. Por isso cada pedido confere antes
//! quem vai recebê-lo, e a sessão termina em vez de fingir que funcionou.

use std::sync::Arc;

use kkvm_input_map::button;
use kkvm_platform::{
    InjectError, Injector, KeyUsage, Limitation, Monitor, Phase, RepeatOwner, ScrollUnit,
    denormalize,
};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MOUSEEVENTF_HWHEEL,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL,
    MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1,
    VK_XBUTTON2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{XBUTTON1, XBUTTON2};

use super::observer::Observer;
use super::sys;
use crate::keys::{PAUSE, Stroke, is_control, stroke};
use crate::pointer::{Fraction, Wheel};

/// Aplica entrada com `SendInput`.
pub struct SendInputInjector {
    /// Trocada nos ensaios para simular um sistema que aceita só uma parte.
    send: fn(&[INPUT]) -> usize,
    /// Trocada nos ensaios para simular um sistema que não deixa consultar o privilégio.
    outranks: fn(HWND) -> Option<bool>,
    observer: Arc<Observer>,
    /// Última janela em primeiro plano, e se ela recusa a nossa entrada.
    front: (usize, bool),
    /// Ctrl pressionados por este lado.
    controls: Vec<KeyUsage>,
    /// Pause muda de código com Ctrl. A subida precisa do mesmo código da descida.
    pause: Option<Stroke>,
    fraction: Fraction,
    wheel: Wheel,
    /// Última lista informada. É a ela que as posições se referem.
    monitors: Vec<Monitor>,
}

impl SendInputInjector {
    pub fn new(observer: Arc<Observer>) -> Self {
        Self {
            send: sys::send,
            outranks: sys::outranks,
            observer,
            front: (0, false),
            controls: Vec::new(),
            pause: None,
            fraction: Fraction::default(),
            wheel: Wheel::default(),
            monitors: Vec::new(),
        }
    }

    #[cfg(test)]
    pub fn with_sender(self, send: fn(&[INPUT]) -> usize) -> Self {
        Self { send, ..self }
    }

    #[cfg(test)]
    pub fn with_ranks(self, outranks: fn(HWND) -> Option<bool>) -> Self {
        Self { outranks, ..self }
    }

    /// Se a janela em primeiro plano descarta o que vem daqui.
    fn is_blocked(&mut self) -> bool {
        let window = sys::foreground();
        if self.front.0 != window as usize {
            // Sem poder consultar o privilégio, a resposta vem da prática.
            let blocked =
                (self.outranks)(window).unwrap_or_else(|| !self.observer.reaches_foreground());
            self.front = (window as usize, blocked);
        }
        self.front.1
    }

    fn apply(&mut self, inputs: &[INPUT]) -> Result<(), InjectError> {
        if self.is_blocked() {
            return Err(InjectError::Rejected);
        }
        self.force(inputs)
    }

    /// Aplica sem conferir quem recebe.
    fn force(&mut self, inputs: &[INPUT]) -> Result<(), InjectError> {
        match (self.send)(inputs) {
            n if n == inputs.len() => Ok(()),
            0 => Err(InjectError::Rejected),
            _ => Err(InjectError::Partial),
        }
    }

    /// Uma soltura é sempre tentada, mas só conta como feita se havia quem a recebesse.
    fn apply_phase(&mut self, phase: Phase, input: INPUT) -> Result<(), InjectError> {
        match phase {
            Phase::Down => self.apply(&[input]),
            Phase::Up => {
                let blocked = self.is_blocked();
                self.force(&[input])?;
                if blocked {
                    Err(InjectError::Rejected)
                } else {
                    Ok(())
                }
            }
        }
    }
}

/// Evento de um botão físico: descida, subida, dado e código virtual.
pub fn button_event(button: u8, swapped: bool) -> Option<(u32, u32, i32, u16)> {
    // `SendInput` fala do botão físico, e o Windows aplica depois a troca escolhida pela pessoa.
    let physical = match (button, swapped) {
        (button::LEFT, true) => button::RIGHT,
        (button::RIGHT, true) => button::LEFT,
        (other, _) => other,
    };
    Some(match physical {
        button::LEFT => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0, VK_LBUTTON),
        button::RIGHT => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0, VK_RBUTTON),
        button::MIDDLE => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0, VK_MBUTTON),
        button::BACK => (
            MOUSEEVENTF_XDOWN,
            MOUSEEVENTF_XUP,
            i32::from(XBUTTON1),
            VK_XBUTTON1,
        ),
        button::FORWARD => (
            MOUSEEVENTF_XDOWN,
            MOUSEEVENTF_XUP,
            i32::from(XBUTTON2),
            VK_XBUTTON2,
        ),
        _ => return None,
    })
}

impl Injector for SendInputInjector {
    fn repeat(&self) -> RepeatOwner {
        let (delay, interval) = sys::keyboard_cadence();
        RepeatOwner::Receiver { delay, interval }
    }

    fn key(&mut self, key: KeyUsage, phase: Phase, _repeat: bool) -> Result<(), InjectError> {
        // Para o Windows, uma segunda descida já é uma repetição.
        let stroke = match self.pause {
            Some(held) if key == PAUSE => held,
            _ => stroke(key, !self.controls.is_empty()).ok_or(InjectError::Unmapped)?,
        };
        let mut flags = 0;
        if stroke.vk == 0 {
            flags |= KEYEVENTF_SCANCODE;
        }
        if stroke.extended {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        if phase == Phase::Up {
            flags |= KEYEVENTF_KEYUP;
        }
        let input = sys::key_input(stroke.vk, u16::from(stroke.scan), flags, sys::OWN);
        self.apply_phase(phase, input)?;
        if key == PAUSE {
            self.pause = (phase == Phase::Down).then_some(stroke);
        }
        if is_control(key) {
            self.controls.retain(|held| *held != key);
            if phase == Phase::Down {
                self.controls.push(key);
            }
        }
        Ok(())
    }

    fn button(&mut self, button: u8, phase: Phase) -> Result<(), InjectError> {
        let (down, up, data, vk) =
            button_event(button, sys::buttons_swapped()).ok_or(InjectError::Unmapped)?;
        let pressing = phase == Phase::Down;
        // O clique vai para quem está sob o ponteiro, mesmo com outra janela em primeiro plano.
        let blocked = match phase {
            Phase::Down => (self.outranks)(sys::under_cursor()),
            Phase::Up => None,
        };
        if blocked == Some(true) {
            return Err(InjectError::Rejected);
        }
        let flags = if pressing { down } else { up };
        self.apply_phase(phase, sys::mouse_input(0, 0, data, flags, sys::OWN))?;
        // Uma janela com mais privilégio descarta sem erro, e só o estado do botão mostra isso.
        if blocked.is_none() && sys::is_down(u32::from(vk)) != pressing {
            return Err(InjectError::Rejected);
        }
        Ok(())
    }

    fn move_by(&mut self, dx: i64, dy: i64) -> Result<(), InjectError> {
        let (x, y) = self.fraction.take(dx, dy);
        if (x, y) == (0, 0) {
            return Ok(());
        }
        // Um deslocamento passaria outra vez pela velocidade e pela aceleração do ponteiro.
        let input = if sys::pointer_is_linear() {
            sys::mouse_input(x, y, 0, MOUSEEVENTF_MOVE, sys::OWN)
        } else {
            let (left, top) = sys::cursor().ok_or(InjectError::Lost)?;
            sys::move_to_pixel(left.saturating_add(x), top.saturating_add(y), sys::OWN)
        };
        self.apply(&[input])
    }

    fn move_to(&mut self, monitor: u8, x: u32, y: u32) -> Result<(), InjectError> {
        if self.monitors.is_empty() {
            self.monitors = sys::monitors();
        }
        let monitor = self
            .monitors
            .get(usize::from(monitor))
            .ok_or(InjectError::Unmapped)?;
        let (x, y) = denormalize(monitor, x, y);
        self.fraction = Fraction::default();
        self.apply(&[sys::move_to_pixel(
            x.round() as i32,
            y.round() as i32,
            sys::OWN,
        )])
    }

    fn scroll(&mut self, dx: i32, dy: i32, unit: ScrollUnit) -> Result<(), InjectError> {
        let (x, y) = self.wheel.take(dx, dy, unit);
        let along = |value, flags| sys::mouse_input(0, 0, value, flags, sys::OWN);
        let both = [along(y, MOUSEEVENTF_WHEEL), along(x, MOUSEEVENTF_HWHEEL)];
        match (x, y) {
            (0, 0) => Ok(()),
            (0, _) => self.apply(&both[..1]),
            (_, 0) => self.apply(&both[1..]),
            _ => self.apply(&both),
        }
    }

    fn held_locally(&mut self, key: KeyUsage) -> Option<bool> {
        self.observer.is_held(key)
    }

    fn monitors(&mut self) -> Vec<Monitor> {
        self.monitors = sys::monitors();
        self.monitors.clone()
    }

    fn limitations(&self) -> Vec<Limitation> {
        limitations()
    }
}

/// O que `SendInput` não alcança.
pub fn limitations() -> Vec<Limitation> {
    let mut list = vec![Limitation::SecureSequences];
    if !sys::is_elevated() {
        list.push(Limitation::HigherPrivilege);
    }
    list
}
