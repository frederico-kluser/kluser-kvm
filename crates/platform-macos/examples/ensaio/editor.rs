//! O que é aplicado chega a um editor de verdade, e o que é capturado não o altera.
//!
//! Abre uma cópia do TextEdit com um arquivo temporário e usa a área de transferência. Supõe o
//! layout US, em que Option+C é ç e Option com N ou E espera a letra do acento.

use crate::cenarios::{COMMAND, D, Guard, control, go, injector, leave, until};
use crate::fisico::Hardware;
use crate::janela::{bring_forward, front};
use kkvm_guard::Captured;
use kkvm_platform::{Injector, KeyUsage, Phase, Platform};
use objc2_core_foundation::{CFRange, CFRetained, CFString, CFType, CGRect};
use std::ffi::c_void;
use std::path::PathBuf;
use std::process::Command;
use std::ptr::{NonNull, null};
use std::time::{Duration, Instant};

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementCreateApplication(pid: i32) -> Option<NonNull<CFType>>;
    fn AXUIElementCopyAttributeValue(
        element: &CFType,
        name: &CFString,
        out: *mut *const CFType,
    ) -> i32;
    fn AXUIElementCopyParameterizedAttributeValue(
        element: &CFType,
        name: &CFString,
        parameter: &CFType,
        out: *mut *const CFType,
    ) -> i32;
    fn AXValueCreate(kind: u32, value: *const c_void) -> Option<NonNull<CFType>>;
    fn AXValueGetValue(value: &CFType, kind: u32, out: *mut c_void) -> u8;
}

const RECT: u32 = 3;
const RANGE: u32 = 4;

fn own(value: *const CFType) -> Option<CFRetained<CFType>> {
    // SAFETY: as funções de cópia e criação entregam a posse de quem as chamou.
    NonNull::new(value.cast_mut()).map(|v| unsafe { CFRetained::from_raw(v) })
}

fn attribute(element: &CFType, name: &'static str) -> Option<CFRetained<CFType>> {
    let mut out = null();
    // SAFETY: o elemento é de acessibilidade e o destino é nosso.
    unsafe { AXUIElementCopyAttributeValue(element, &CFString::from_static_str(name), &mut out) };
    own(out)
}

struct Editor {
    pid: i32,
    file: PathBuf,
    text: CFRetained<CFType>,
}

impl Editor {
    fn open() -> Self {
        let file = std::env::temp_dir().join(format!("kkvm-ensaio-{}.txt", std::process::id()));
        std::fs::write(&file, "").expect("arquivo temporário");
        let run = |program: &str, args: &[&str]| {
            let path = file.to_str().expect("caminho");
            let args = args.iter().map(|a| if *a == "{}" { path } else { *a });
            let out = Command::new(program).args(args).output().expect(program);
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        run("open", &["-n", "-F", "-a", "TextEdit", "{}"]);
        let limit = Instant::now() + Duration::from_secs(15);
        loop {
            assert!(Instant::now() < limit, "o editor não ficou pronto");
            std::thread::sleep(Duration::from_millis(250));
            let Ok(pid) = run("pgrep", &["-n", "-x", "TextEdit"]).parse::<i32>() else {
                continue;
            };
            if front().is_none_or(|(owner, _)| owner != pid) {
                bring_forward(pid);
                continue;
            }
            // SAFETY: criação simples, com a posse entregue a nós.
            let app = unsafe { AXUIElementCreateApplication(pid) }.expect("editor");
            let app = own(app.as_ptr()).expect("editor");
            let focused = attribute(&app, "AXFocusedUIElement");
            if let Some(text) = focused.filter(|e| attribute(e, "AXValue").is_some()) {
                return Self { pid, file, text };
            }
        }
    }

    fn read(&self, name: &'static str) -> String {
        attribute(&self.text, name)
            .and_then(|v| v.downcast::<CFString>().ok())
            .map(|s| s.to_string())
            .unwrap_or_default()
    }

    /// Espera o texto ou a seleção ficar assim, com o editor na frente.
    fn expect(&self, name: &'static str, wanted: &str) {
        until(&format!("{name} = {wanted}"), || self.read(name) == wanted);
        let owner = front().map(|(pid, _)| pid);
        assert_eq!(owner, Some(self.pid), "o editor perdeu o primeiro plano");
        println!("{name}: “{wanted}”");
    }

    /// Meio da borda esquerda de um caractere.
    fn before(&self, index: isize) -> (f64, f64) {
        let range = CFRange {
            location: index,
            length: 1,
        };
        let mut area = CGRect::default();
        let mut out = null();
        // SAFETY: os tipos são os documentados para cada código, e os destinos são nossos.
        let known = unsafe {
            let parameter = AXValueCreate(RANGE, (&raw const range).cast()).expect("intervalo");
            let parameter = own(parameter.as_ptr()).expect("intervalo");
            let name = CFString::from_static_str("AXBoundsForRange");
            AXUIElementCopyParameterizedAttributeValue(&self.text, &name, &parameter, &mut out);
            let value = own(out).expect("posição do texto");
            AXValueGetValue(&value, RECT, (&raw mut area).cast())
        };
        assert_ne!(known, 0, "posição do texto");
        (area.origin.x, area.origin.y + area.size.height / 2.0)
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        let _ = Command::new("kill").arg(self.pid.to_string()).status();
        let _ = std::fs::remove_file(&self.file);
    }
}

fn press(inject: &mut dyn Injector, held: Option<u16>, usage: u16) {
    let mut key = |usage, phase| {
        let key = KeyUsage::keyboard(usage);
        inject.key(key, phase, false).expect("tecla");
    };
    held.into_iter().for_each(|k| key(k, Phase::Down));
    key(usage, Phase::Down);
    key(usage, Phase::Up);
    held.into_iter().for_each(|k| key(k, Phase::Up));
}

const OPTION: Option<u16> = Some(0xE2);
const CMD: Option<u16> = Some(0xE3);
const A: u16 = 0x04;
const C: u16 = 0x06;
const E: u16 = 0x08;
const N: u16 = 0x11;
const O: u16 = 0x12;
const V: u16 = 0x19;
const RIGHT: u16 = 0x4F;
// Códigos do macOS, para o teclado simulado.
const CUT: u16 = 0x07;
const DELETE: u16 = 0x33;

/// Cedilha, til, agudo, atalhos, duplo clique e arraste, lidos de volta pela acessibilidade. Depois,
/// o controle de outro computador com o editor na frente.
pub fn editor(platform: Box<dyn Platform>) {
    const TEXT: &str = "AXValue";
    const SELECTION: &str = "AXSelectedText";
    let editor = Editor::open();
    let mut inject = injector(&*platform);
    let inject = &mut *inject;
    for (held, usage) in [
        (None, A),
        (OPTION, C),
        (OPTION, N),
        (None, A),
        (None, O),
        (OPTION, E),
        (None, E),
    ] {
        press(inject, held, usage);
    }
    editor.expect(TEXT, "açãoé");

    press(inject, CMD, A);
    // 12 34
    for usage in [0x1E, 0x1F, 0x2C, 0x20, 0x21] {
        press(inject, None, usage);
    }
    editor.expect(TEXT, "12 34");
    for (held, usage) in [(CMD, A), (CMD, C), (None, RIGHT), (CMD, V)] {
        press(inject, held, usage);
    }
    editor.expect(TEXT, "12 3412 34");

    go(inject, editor.before(5));
    for phase in [Phase::Down, Phase::Up, Phase::Down, Phase::Up] {
        inject.button(1, phase).expect("botão");
    }
    editor.expect(SELECTION, "3412");
    go(inject, editor.before(0));
    inject.button(1, Phase::Down).expect("botão");
    go(inject, editor.before(2));
    inject.button(1, Phase::Up).expect("botão");
    editor.expect(SELECTION, "12");

    let hardware = Hardware::open();
    let mut capture = platform.capture().expect("captura");
    let (guard, mut reader) = Guard::new();
    control(&mut *capture, &guard);
    hardware.tap(D.1);
    // Recortar, apagar e clicar: qualquer um mudaria o texto ou a seleção.
    hardware.modifier(COMMAND.1, 0x10_0008);
    hardware.tap(CUT);
    hardware.modifier(COMMAND.1, 0);
    hardware.tap(DELETE);
    hardware.button(0, true);
    hardware.button(0, false);
    let mut edges = 0;
    until("tudo capturado", || {
        reader.drain(&mut |c| {
            edges += u32::from(matches!(c, Captured::Key { .. } | Captured::Button { .. }));
        });
        edges == 10
    });
    std::thread::sleep(Duration::from_millis(500));
    editor.expect(TEXT, "12 3412 34");
    editor.expect(SELECTION, "12");
    leave(&mut *capture, &guard, hardware);
    hardware.tap(D.1);
    editor.expect(TEXT, "d 3412 34");
}
