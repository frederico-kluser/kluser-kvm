//! Teclado e mouse simulados no nível físico. Nenhum aparelho participa.

use objc2_io_kit::{IOHIDSetModifierLockState, kIOHIDCapsLockState};
use std::ffi::{CStr, c_char, c_void};

#[repr(C)]
struct Location {
    x: i16,
    y: i16,
}

/// `NXEventData`, com folga.
#[repr(C, align(8))]
struct Data([u8; 64]);

impl Data {
    fn new() -> Self {
        Self([0; 64])
    }

    fn put<const N: usize>(mut self, at: usize, bytes: [u8; N]) -> Self {
        self.0[at..at + N].copy_from_slice(&bytes);
        self
    }
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    static mach_task_self_: u32;
    fn IOServiceMatching(name: *const c_char) -> *mut c_void;
    fn IOServiceGetMatchingService(port: u32, matching: *mut c_void) -> u32;
    fn IOServiceOpen(service: u32, task: u32, kind: u32, out: *mut u32) -> i32;
    fn IOHIDPostEvent(
        connection: u32,
        kind: u32,
        location: Location,
        data: *const Data,
        version: u32,
        flags: u32,
        options: u32,
    ) -> i32;
}

const SERVICE: &CStr = c"IOHIDSystem";

/// Um teclado e um mouse que não existem.
#[derive(Clone, Copy)]
pub struct Hardware(u32);

impl Hardware {
    pub fn open() -> Self {
        let mut connection = 0;
        // SAFETY: nomes e destinos são nossos, e o dicionário é consumido pela busca.
        let status = unsafe {
            let service = IOServiceGetMatchingService(0, IOServiceMatching(SERVICE.as_ptr()));
            IOServiceOpen(service, mach_task_self_, 1, &mut connection)
        };
        assert_eq!(status, 0, "sem acesso ao sistema de entrada");
        Self(connection)
    }

    fn post(self, kind: u32, at: (i16, i16), data: &Data, flags: u32, options: u32) {
        let location = Location { x: at.0, y: at.1 };
        // SAFETY: a conexão está aberta e os dados têm pelo menos o tamanho de `NXEventData`.
        let status = unsafe { IOHIDPostEvent(self.0, kind, location, data, 2, flags, options) };
        assert_eq!(status, 0, "o sistema recusou o evento simulado");
    }

    /// Tecla comum, pelo código do macOS.
    pub fn key(self, code: u16, down: bool) {
        let data = Data::new().put(8, code.to_ne_bytes());
        self.post(if down { 10 } else { 11 }, (0, 0), &data, 0, 0);
    }

    pub fn tap(self, code: u16) {
        self.key(code, true);
        self.key(code, false);
    }

    /// Modificador: `flags` é o que fica pressionado depois dele.
    pub fn modifier(self, code: u16, flags: u32) {
        let data = Data::new().put(8, code.to_ne_bytes());
        self.post(12, (0, 0), &data, flags, 1);
    }

    /// A trava de Caps Lock, que o teclado troca por conta própria.
    pub fn caps_lock(self, on: bool) {
        let status = IOHIDSetModifierLockState(self.0, kIOHIDCapsLockState as i32, on);
        assert_eq!(status, 0, "o sistema recusou a trava");
    }

    /// Botão esquerdo (0) ou direito (1).
    pub fn button(self, number: u8, down: bool) {
        let data = Data::new()
            .put(4, 1i32.to_ne_bytes())
            .put(8, [if down { 255 } else { 0 }, number]);
        let kind = 1 + 2 * u32::from(number) + u32::from(!down);
        self.post(kind, (0, 0), &data, 0, 0);
    }

    /// Tecla de mídia, pelo código auxiliar do macOS.
    pub fn media(self, code: u8, down: bool) {
        let state = if down { 0x0A00 } else { 0x0B00 };
        let data = Data::new()
            .put(2, 8i16.to_ne_bytes())
            .put(4, ((u32::from(code) << 16) | state).to_ne_bytes())
            .put(8, u32::MAX.to_ne_bytes());
        self.post(14, (0, 0), &data, 0, 0);
    }

    pub fn motion(self, dx: i16, dy: i16) {
        let data = Data::new()
            .put(0, i32::from(dx).to_ne_bytes())
            .put(4, i32::from(dy).to_ne_bytes());
        self.post(5, (dx, dy), &data, 0, 4);
    }

    /// Entalhes de roda. O sentido visto pelos programas depende da rolagem natural.
    pub fn wheel(self, notches: i16) {
        let data = Data::new()
            .put(0, notches.to_ne_bytes())
            .put(8, (i32::from(notches) << 16).to_ne_bytes())
            .put(20, (i32::from(notches) * 10).to_ne_bytes());
        self.post(22, (0, 0), &data, 0, 0);
    }
}
