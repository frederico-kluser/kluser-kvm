//! Teclado e mouse físicos deste computador. O que é aplicado por programas na sessão não aparece
//! aqui.

use crate::keys::{SIDES, flags};
use objc2_core_graphics::{CGEventSource, CGEventSourceStateID, CGMouseButton};

const PHYSICAL: CGEventSourceStateID = CGEventSourceStateID::HIDSystemState;

/// Se uma tecla está pressionada no teclado físico.
pub(crate) fn key(code: u16) -> bool {
    CGEventSource::key_state(PHYSICAL, code)
}

/// Se há tecla comum pressionada. Modificadores ficam de fora: eles chegam ao tap mesmo quando o
/// teclado não chega.
pub(crate) fn typing() -> bool {
    (0..0x80)
        .filter(|code| !(0x36..=0x3F).contains(code))
        .any(key)
}

/// Se nada está pressionado. A trava de Caps Lock aparece como tecla pressionada e não conta.
pub(crate) fn neutral() -> bool {
    const HELD: u64 = SIDES | flags::SHIFT | flags::CONTROL | flags::OPTION | flags::COMMAND;
    !typing()
        && CGEventSource::flags_state(PHYSICAL).0 & HELD == 0
        && !(0..32).any(|button| CGEventSource::button_state(PHYSICAL, CGMouseButton(button)))
}
