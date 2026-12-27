//! Os monitores deste computador.

use kkvm_media::Area;
use objc2_core_graphics::{CGDirectDisplayID, CGDisplayBounds, CGError, CGGetActiveDisplayList};

use crate::place::Place;

/// Se há algum monitor aceso.
pub(super) fn exist() -> bool {
    !active().is_empty()
}

/// A área de um monitor, se há um exatamente neste lugar.
pub(super) fn locate(place: Place) -> Option<Area> {
    let there = |id: CGDirectDisplayID| {
        let bounds = CGDisplayBounds(id);
        let (origin, size) = (bounds.origin, bounds.size);
        (origin.x, origin.y, size.width, size.height)
            == (place.x, place.y, place.width, place.height)
    };
    active().into_iter().any(there).then(|| place.area())
}

fn active() -> Vec<CGDirectDisplayID> {
    let (mut ids, mut count) = ([0; 32], 0);
    // SAFETY: a lista tem o tamanho informado.
    let status = unsafe { CGGetActiveDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut count) };
    let count = if status == CGError::Success { count } else { 0 };
    ids[..count as usize].to_vec()
}
