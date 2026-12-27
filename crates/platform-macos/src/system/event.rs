//! Leitura e criação de eventos do CoreGraphics.

use crate::capture::{Cursor, Input};
use crate::inject::{Action, Output};
use crate::keys::KeyEvent;
use crate::pointer::Point;
use crate::wheel::{Axis, Wheel};
use kkvm_platform::Phase;
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
use objc2_core_foundation::{CFRetained, CGPoint};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation,
    CGEventType, CGMouseButton, CGScrollEventUnit,
};
use objc2_foundation::NSPoint;

/// Marca dos eventos criados aqui, ignorada na captura e na observação.
const MARK: i64 = 0x6B6B_766D;

/// Evento do sistema que leva teclas de mídia e avisos de botão.
const SYSTEM_DEFINED: CGEventType = CGEventType(14);
const AUXILIARY_KEY: i16 = 8;
const AUXILIARY_BUTTONS: i16 = 7;

const fn mask(kinds: &[CGEventType]) -> u64 {
    let (mut bits, mut i) = (0, 0);
    while i < kinds.len() {
        bits |= 1 << kinds[i].0;
        i += 1;
    }
    bits
}

/// Só teclas.
pub(crate) const KEYS: u64 = mask(&[
    CGEventType::KeyDown,
    CGEventType::KeyUp,
    CGEventType::FlagsChanged,
    SYSTEM_DEFINED,
]);

/// Botões, movimento e rolagem.
pub(crate) const POINTER: u64 = mask(&[
    CGEventType::LeftMouseDown,
    CGEventType::LeftMouseUp,
    CGEventType::RightMouseDown,
    CGEventType::RightMouseUp,
    CGEventType::OtherMouseDown,
    CGEventType::OtherMouseUp,
    CGEventType::MouseMoved,
    CGEventType::LeftMouseDragged,
    CGEventType::RightMouseDragged,
    CGEventType::OtherMouseDragged,
    CGEventType::ScrollWheel,
]);

fn integer(event: &CGEvent, field: CGEventField) -> i64 {
    CGEvent::integer_value_field(Some(event), field)
}

fn double(event: &CGEvent, field: CGEventField) -> f64 {
    CGEvent::double_value_field(Some(event), field)
}

/// Se fomos nós que criamos o evento.
pub(crate) fn is_ours(event: &CGEvent) -> bool {
    integer(event, CGEventField::EventSourceUserData) == MARK
}

/// Traduz um evento recebido pelo tap.
pub(crate) fn read(kind: CGEventType, event: &CGEvent) -> Input {
    let code = || integer(event, CGEventField::KeyboardEventKeycode) as u16;
    let button = |phase| Input::Button {
        number: integer(event, CGEventField::MouseEventButtonNumber),
        phase,
    };
    match kind {
        CGEventType::KeyDown => Input::Key(KeyEvent::Down {
            code: code(),
            repeat: integer(event, CGEventField::KeyboardEventAutorepeat) != 0,
        }),
        CGEventType::KeyUp => Input::Key(KeyEvent::Up { code: code() }),
        CGEventType::FlagsChanged => Input::Key(KeyEvent::Flags {
            code: code(),
            flags: CGEvent::flags(Some(event)).0,
        }),
        SYSTEM_DEFINED => system_defined(event),
        CGEventType::LeftMouseDown | CGEventType::RightMouseDown | CGEventType::OtherMouseDown => {
            button(Phase::Down)
        }
        CGEventType::LeftMouseUp | CGEventType::RightMouseUp | CGEventType::OtherMouseUp => {
            button(Phase::Up)
        }
        CGEventType::MouseMoved
        | CGEventType::LeftMouseDragged
        | CGEventType::RightMouseDragged
        | CGEventType::OtherMouseDragged => {
            let at = CGEvent::location(Some(event));
            Input::Motion {
                delta: Point {
                    x: double(event, CGEventField::MouseEventDeltaX),
                    y: double(event, CGEventField::MouseEventDeltaY),
                },
                at: Point { x: at.x, y: at.y },
            }
        }
        CGEventType::ScrollWheel => Input::Wheel(wheel(event)),
        _ => Input::Other,
    }
}

fn system_defined(event: &CGEvent) -> Input {
    autoreleasepool(|_| {
        let Some(event) = NSEvent::eventWithCGEvent(event) else {
            return Input::Other;
        };
        match event.subtype().0 {
            AUXILIARY_KEY => Input::Key(KeyEvent::Auxiliary {
                data: event.data1() as i64,
            }),
            AUXILIARY_BUTTONS => Input::ButtonEcho,
            _ => Input::Other,
        }
    })
}

fn wheel(event: &CGEvent) -> Wheel {
    let axis = |lines, points, raw| Axis {
        lines: integer(event, lines),
        points: double(event, points),
        raw: double(event, raw),
    };
    Wheel {
        continuous: integer(event, CGEventField::ScrollWheelEventIsContinuous) != 0,
        vertical: axis(
            CGEventField::ScrollWheelEventDeltaAxis1,
            CGEventField::ScrollWheelEventPointDeltaAxis1,
            CGEventField::ScrollWheelEventRawDeltaAxis1,
        ),
        horizontal: axis(
            CGEventField::ScrollWheelEventDeltaAxis2,
            CGEventField::ScrollWheelEventPointDeltaAxis2,
            CGEventField::ScrollWheelEventRawDeltaAxis2,
        ),
    }
}

/// Cria e entrega eventos marcados.
pub(crate) struct Poster(Option<CFRetained<CGEventSource>>);

// SAFETY: a fonte é um objeto do CoreFoundation, com contagem de referências atômica, configurada só
// na criação. Quem a compartilha entre threads a usa atrás de uma trava.
unsafe impl Send for Poster {}
// SAFETY: idem.
unsafe impl Sync for Poster {}

impl Poster {
    pub(crate) fn new() -> Self {
        let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState);
        // Por padrão, aplicar um evento suspende o teclado e o mouse físicos por um instante.
        CGEventSource::set_local_events_suppression_interval(source.as_deref(), 0.0);
        Self(source)
    }

    /// Cria o evento. Só `flags` diz quais modificadores valem.
    pub(crate) fn create(&self, output: Output) -> Option<CFRetained<CGEvent>> {
        let source = self.0.as_deref();
        match output {
            Output::Key {
                code,
                phase,
                repeat,
            } => {
                let event = CGEvent::new_keyboard_event(source, code, phase == Phase::Down)?;
                CGEvent::set_integer_value_field(
                    Some(&event),
                    CGEventField::KeyboardEventAutorepeat,
                    i64::from(repeat),
                );
                Some(event)
            }
            Output::Auxiliary {
                code,
                phase,
                repeat,
            } => auxiliary(code, phase, repeat),
            Output::Pointer {
                at,
                action,
                delta,
                click,
            } => {
                let (kind, button) = pointer(action);
                let event =
                    CGEvent::new_mouse_event(source, kind, native(at), CGMouseButton(button))?;
                for (field, value) in [
                    (CGEventField::MouseEventDeltaX, delta.0),
                    (CGEventField::MouseEventDeltaY, delta.1),
                    (CGEventField::MouseEventClickState, click),
                ] {
                    CGEvent::set_integer_value_field(Some(&event), field, value);
                }
                Some(event)
            }
            Output::Scroll { at, turn } => {
                let unit = if turn.points {
                    CGScrollEventUnit::Pixel
                } else {
                    CGScrollEventUnit::Line
                };
                let event = CGEvent::new_scroll_wheel_event2(
                    source,
                    unit,
                    2,
                    turn.vertical,
                    turn.horizontal,
                    0,
                )?;
                CGEvent::set_location(Some(&event), native(at));
                Some(event)
            }
        }
    }

    /// Marca e entrega na sessão, para que o estado físico continue sendo só o do teclado e do mouse
    /// daqui.
    pub(crate) fn post(&self, event: &CGEvent, flags: u64) {
        CGEvent::set_flags(Some(event), CGEventFlags(flags));
        CGEvent::set_integer_value_field(Some(event), CGEventField::EventSourceUserData, MARK);
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(event));
    }
}

fn auxiliary(code: u8, phase: Phase, repeat: bool) -> Option<CFRetained<CGEvent>> {
    let state = match phase {
        Phase::Down => 0x0A,
        Phase::Up => 0x0B,
    };
    let data = (isize::from(code) << 16) | (state << 8) | isize::from(repeat);
    autoreleasepool(|_| {
        let event = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
            NSEventType::SystemDefined,
            NSPoint::ZERO,
            NSEventModifierFlags::empty(),
            0.0,
            0,
            None,
            AUXILIARY_KEY,
            data,
            -1,
        )?;
        event.CGEvent().map(Into::into)
    })
}

const fn pointer(action: Action) -> (CGEventType, u32) {
    match action {
        Action::Move => (CGEventType::MouseMoved, 0),
        Action::Press(0) => (CGEventType::LeftMouseDown, 0),
        Action::Press(1) => (CGEventType::RightMouseDown, 1),
        Action::Press(n) => (CGEventType::OtherMouseDown, n),
        Action::Release(0) => (CGEventType::LeftMouseUp, 0),
        Action::Release(1) => (CGEventType::RightMouseUp, 1),
        Action::Release(n) => (CGEventType::OtherMouseUp, n),
        Action::Drag(0) => (CGEventType::LeftMouseDragged, 0),
        Action::Drag(1) => (CGEventType::RightMouseDragged, 1),
        Action::Drag(n) => (CGEventType::OtherMouseDragged, n),
    }
}

fn native(at: Point) -> CGPoint {
    CGPoint { x: at.x, y: at.y }
}

/// Onde o cursor está.
pub(crate) fn cursor() -> Option<Point> {
    let event = CGEvent::new(None)?;
    let at = CGEvent::location(Some(&event));
    Some(Point { x: at.x, y: at.y })
}

impl Cursor for Poster {
    fn position(&self) -> Option<Point> {
        cursor()
    }

    fn place(&self, at: Point) {
        let output = Output::Pointer {
            at,
            action: Action::Move,
            delta: (0, 0),
            click: 0,
        };
        if let Some(event) = self.create(output) {
            // As flags da pessoa ficam como estão.
            let flags = CGEvent::flags(Some(&event)).0;
            self.post(&event, flags);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{flags, marks};

    /// Só cria os eventos. Uma fonte privada não traz o estado da sessão.
    #[test]
    fn a_marca_de_cada_tecla_e_a_que_o_sistema_poe() {
        const FN_KEY: u16 = 0x3F;
        const OWN: u64 = flags::FN | flags::HELP | flags::NUMPAD;
        let source = CGEventSource::new(CGEventSourceStateID::Private);
        for code in (0..0x80).filter(|code| *code != FN_KEY) {
            for down in [true, false] {
                let event = CGEvent::new_keyboard_event(source.as_deref(), code, down);
                let created = CGEvent::flags(event.as_deref()).0;
                assert_eq!(created & OWN, marks(code), "{code:#x}");
            }
        }
    }
}
