//! Do código do Windows para a tecla física, e de volta.

use kkvm_input_map::{WinKey, from_windows, to_windows};
use kkvm_platform::KeyUsage;

/// Marca que o gancho põe no scan code do que o próprio sistema inventou: o Ctrl que acompanha o
/// AltGr e o Shift que some em volta do teclado numérico.
const INVENTED: u32 = 0x200;

const VK_CANCEL: u32 = 0x03;
const VK_PAUSE: u32 = 0x13;
const VK_SNAPSHOT: u32 = 0x2C;
const VK_NUMLOCK: u32 = 0x90;
const VK_PACKET: u32 = 0xE7;

pub(crate) const PRINT_SCREEN: KeyUsage = KeyUsage::keyboard(0x46);
pub(crate) const PAUSE: KeyUsage = KeyUsage::keyboard(0x48);
pub(crate) const NUM_LOCK: KeyUsage = KeyUsage::keyboard(0x53);
const RIGHT_SHIFT: KeyUsage = KeyUsage::keyboard(0xE5);
pub(crate) const LEFT_CONTROL: KeyUsage = KeyUsage::keyboard(0xE0);
const RIGHT_CONTROL: KeyUsage = KeyUsage::keyboard(0xE4);

/// O que um evento de teclado representa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Seen {
    /// Tecla do mapa comum.
    Key(KeyUsage),
    /// Inventado pelo sistema em nome desta tecla. Ninguém a tocou, e o evento não trafega.
    Invented(KeyUsage),
    /// Sem equivalente.
    Unknown,
}

/// Interpreta um evento do gancho de teclado.
pub(crate) fn resolve(vk: u32, scan: u32, extended: bool) -> Seen {
    // Com `KEYEVENTF_UNICODE` o campo do scan code traz um caractere, não uma posição.
    if vk == VK_PACKET {
        return Seen::Unknown;
    }
    if scan & INVENTED != 0 {
        return match resolve(vk, scan & !INVENTED, extended) {
            Seen::Key(key) => Seen::Invented(key),
            other => other,
        };
    }
    let key = match (scan, extended) {
        // O gancho marca o Shift direito como estendido, embora o teclado não o faça.
        (0x36, _) => Some(RIGHT_SHIFT),
        // Print Screen com Alt.
        (0x54, false) => Some(PRINT_SCREEN),
        // Pause com Ctrl.
        (0x46, true) => Some(PAUSE),
        // Num Lock aplicado por outro programa, sem o prefixo que o teclado manda. Pause vem sem ele.
        (0x45, false) if vk == VK_NUMLOCK => Some(NUM_LOCK),
        _ => u8::try_from(scan)
            .ok()
            .and_then(|scan| from_windows(WinKey { scan, extended })),
    };
    key.map_or(Seen::Unknown, Seen::Key)
}

/// Scan code de um evento que só traz o código virtual, comum em entrada sintética. `mapped` é a
/// resposta de `MapVirtualKeyW` com `MAPVK_VK_TO_VSC_EX`, que esquece o prefixo das teclas de
/// navegação e responde `E1 1D` para Pause.
pub(crate) fn scan_from_vk(vk: u32, mapped: u32) -> (u32, bool) {
    match vk {
        VK_PAUSE => (0x45, false),
        0x21..=0x28 | 0x2D | 0x2E => (mapped & 0xFF, true),
        _ => (mapped & 0xFF, mapped >> 8 == 0xE0),
    }
}

/// Como aplicar uma tecla.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stroke {
    /// Código virtual, ou zero para aplicar pelo scan code.
    pub vk: u16,
    pub scan: u8,
    pub extended: bool,
}

/// Escolhe o código que o Windows entende como `key`. `control` diz se um Ctrl está pressionado.
pub(crate) fn stroke(key: KeyUsage, control: bool) -> Option<Stroke> {
    let WinKey { scan, extended } = to_windows(key)?;
    let by_scan = |scan, extended| Stroke {
        vk: 0,
        scan,
        extended,
    };
    Some(match key {
        // O teclado manda Ctrl+Break no lugar de Ctrl+Pause.
        PAUSE if control => by_scan(0x46, true),
        // A sequência `E1 1D 45` não cabe em `SendInput`, e `45` sozinho é Num Lock.
        PAUSE => Stroke {
            vk: VK_PAUSE as u16,
            scan,
            extended,
        },
        // Só assim o Windows entrega o mesmo que o teclado: pelo scan code, ou a tecla não existe ou
        // chega aos aplicativos com o código de Pause.
        NUM_LOCK => Stroke {
            vk: VK_NUMLOCK as u16,
            scan,
            extended,
        },
        _ => by_scan(scan, extended),
    })
}

/// Se a tecla é um Ctrl.
pub(crate) fn is_control(key: KeyUsage) -> bool {
    matches!(key, LEFT_CONTROL | RIGHT_CONTROL)
}

/// Código virtual para `RegisterHotKey`. `scan_to_vk` é `MapVirtualKeyW` com
/// `MAPVK_VSC_TO_VK_EX`. Modificadores e o bloco numérico, cujo código depende de Shift e de Num
/// Lock, não têm um código único e devolvem `None`.
pub(crate) fn hotkey_vk(key: KeyUsage, scan_to_vk: impl Fn(u32) -> u32) -> Option<u32> {
    let WinKey { scan, extended } = to_windows(key)?;
    let keypad = key.page == KeyUsage::KEYBOARD_PAGE && (0x59..=0x63).contains(&key.usage);
    let vk = match key {
        _ if key.is_modifier() || keypad => 0,
        PAUSE => VK_PAUSE,
        PRINT_SCREEN => VK_SNAPSHOT,
        NUM_LOCK => VK_NUMLOCK,
        _ => scan_to_vk(u32::from(scan) | if extended { 0xE000 } else { 0 }),
    };
    (vk != 0 && vk != VK_CANCEL).then_some(vk)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kkvm_input_map::ALL;

    fn kb(usage: u16) -> KeyUsage {
        KeyUsage::keyboard(usage)
    }

    #[test]
    fn toda_tecla_do_mapa_e_reconhecida_na_captura() {
        for entry in ALL {
            let Some(WinKey { scan, extended }) = entry.windows.from_native() else {
                continue;
            };
            // O código virtual não importa quando o scan code é regular.
            assert_eq!(
                resolve(0, u32::from(scan), extended),
                Seen::Key(entry.key),
                "{}",
                entry.label
            );
        }
    }

    #[test]
    fn codigos_irregulares_medidos_no_gancho() {
        // (vk, scan, estendida) → tecla
        for (vk, scan, extended, key) in [
            (0xA1, 0x36, true, kb(0xE5)),
            (0xA1, 0x36, false, kb(0xE5)),
            (VK_SNAPSHOT, 0x37, true, PRINT_SCREEN),
            (VK_SNAPSHOT, 0x54, false, PRINT_SCREEN),
            (VK_PAUSE, 0x45, false, PAUSE),
            (VK_CANCEL, 0x46, true, PAUSE),
            (VK_NUMLOCK, 0x45, true, NUM_LOCK),
            (VK_NUMLOCK, 0x45, false, NUM_LOCK),
            // Com Ctrl, o código virtual do Num Lock vira o de Pause; a posição não muda.
            (VK_PAUSE, 0x45, true, NUM_LOCK),
            (VK_CANCEL, 0x46, false, kb(0x47)),
            (0xA5, 0x38, true, kb(0xE6)),
            // O mesmo 4 do numérico, com e sem Num Lock.
            (0x64, 0x4B, false, kb(0x5C)),
            (0x25, 0x4B, false, kb(0x5C)),
            (0x25, 0x4B, true, kb(0x50)),
            (0xC1, 0x73, false, kb(0x87)),
            (0xC2, 0x7E, false, kb(0x85)),
        ] {
            assert_eq!(
                resolve(vk, scan, extended),
                Seen::Key(key),
                "vk {vk:#x} scan {scan:#x}"
            );
        }
    }

    #[test]
    fn o_que_o_sistema_inventa_nao_e_tecla() {
        for (vk, scan, extended, key) in [
            (0xA2, 0x21D, false, LEFT_CONTROL),
            (0xA0, 0x22A, false, kb(0xE1)),
            (0xA1, 0x236, true, RIGHT_SHIFT),
        ] {
            assert_eq!(resolve(vk, scan, extended), Seen::Invented(key));
        }
        // Um caractere injetado pode ter qualquer valor, inclusive o de um scan code ou da marca.
        for scan in [0x1E, 0xE7, 0x21D, 0x2_03] {
            assert_eq!(resolve(VK_PACKET, scan, false), Seen::Unknown);
        }
        assert_eq!(resolve(0xFF, 0, false), Seen::Unknown);
        assert_eq!(resolve(0xE8, 0, false), Seen::Unknown);
    }

    #[test]
    fn evento_sem_scan_code_usa_o_codigo_virtual() {
        // (vk, resposta de MapVirtualKeyW, tecla), com as respostas medidas no Windows.
        for (vk, mapped, key) in [
            (0x41, 0x1E, kb(0x04)),
            (0x25, 0x4B, kb(0x50)),
            (0x2E, 0x53, kb(0x4C)),
            (0x21, 0x49, kb(0x4B)),
            (0x5B, 0xE05B, kb(0xE3)),
            (0xA3, 0xE01D, kb(0xE4)),
            (0xA5, 0xE038, kb(0xE6)),
            (VK_PAUSE, 0xE11D, PAUSE),
            (VK_CANCEL, 0xE046, PAUSE),
            (VK_SNAPSHOT, 0x54, PRINT_SCREEN),
            (VK_NUMLOCK, 0x45, NUM_LOCK),
            (0x6F, 0xE035, kb(0x54)),
            (0xAF, 0xE030, KeyUsage::consumer(0xE9)),
            (0xB3, 0xE022, KeyUsage::consumer(0xCD)),
        ] {
            let (scan, extended) = scan_from_vk(vk, mapped);
            assert_eq!(resolve(vk, scan, extended), Seen::Key(key), "vk {vk:#x}");
        }
    }

    #[test]
    fn aplicar_e_capturar_dao_a_mesma_tecla() {
        for entry in ALL {
            let Some(stroke) = stroke(entry.key, false) else {
                assert_eq!(to_windows(entry.key), None, "{}", entry.label);
                continue;
            };
            let expected = if entry.windows.from_native().is_some() {
                entry.key
            } else {
                // A cerquilha ISO divide o código com a barra invertida.
                kb(0x31)
            };
            assert_eq!(
                resolve(
                    u32::from(stroke.vk),
                    u32::from(stroke.scan),
                    stroke.extended
                ),
                Seen::Key(expected),
                "{}",
                entry.label
            );
        }
        assert_eq!(stroke(KeyUsage::consumer(0x6F), false), None, "brilho");
        assert_eq!(stroke(kb(0xFFF), false), None);
    }

    #[test]
    fn pause_e_num_lock_tem_caminho_proprio() {
        let pause = stroke(PAUSE, false).unwrap();
        assert_eq!((pause.vk, pause.scan, pause.extended), (0x13, 0x45, false));
        let broken = stroke(PAUSE, true).unwrap();
        assert_eq!((broken.vk, broken.scan, broken.extended), (0, 0x46, true));
        let lock = stroke(NUM_LOCK, false).unwrap();
        assert_eq!((lock.vk, lock.scan, lock.extended), (0x90, 0x45, true));
        assert!(is_control(kb(0xE0)) && is_control(kb(0xE4)) && !is_control(kb(0xE1)));
    }

    #[test]
    fn tecla_de_saida_precisa_de_codigo_unico() {
        let map = |code: u32| match code {
            0x42 => 0x77,
            0x46 => 0x91,
            0xE047 | 0x47 => 0x24,
            _ => 0,
        };
        assert_eq!(hotkey_vk(kb(0x41), map), Some(0x77), "F8");
        assert_eq!(hotkey_vk(kb(0x47), map), Some(0x91), "Scroll Lock");
        assert_eq!(hotkey_vk(kb(0x4A), map), Some(0x24), "Home");
        assert_eq!(hotkey_vk(PAUSE, map), Some(VK_PAUSE));
        assert_eq!(hotkey_vk(PRINT_SCREEN, map), Some(VK_SNAPSHOT));
        assert_eq!(hotkey_vk(kb(0x5F), map), None, "7 do numérico vira Home");
        assert_eq!(hotkey_vk(kb(0xE4), map), None, "modificador");
        assert_eq!(hotkey_vk(kb(0x68), map), None, "sem código no layout");
    }
}
