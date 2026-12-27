//! Tabela única, ordenada por uso HID. Uma linha por tecla.
//!
//! Colunas: uso HID, código do Linux, scan code do Windows, código do macOS e nome. Os vetores em
//! `fixtures/layouts` conferem as linhas de cada formato, e `tests/fontes.rs` compara a tabela com
//! os cabeçalhos dos próprios sistemas quando eles estão disponíveis.

use crate::Code::{self, Alias, Both, Missing};
use crate::MacKey::{self, Auxiliary, Virtual};
use crate::{KeyUsage, WinKey};

/// Uma tecla e seus códigos em cada sistema.
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    /// Uso HID.
    pub key: KeyUsage,
    /// Linux.
    pub evdev: Code<u16>,
    /// Windows.
    pub windows: Code<WinKey>,
    /// macOS.
    pub mac: Code<MacKey>,
    /// Nome para a interface.
    pub label: &'static str,
}

const fn win(scan: u8, extended: bool) -> WinKey {
    WinKey { scan, extended }
}

const fn row(
    key: KeyUsage,
    evdev: Code<u16>,
    windows: Code<WinKey>,
    mac: Code<MacKey>,
    label: &'static str,
) -> Entry {
    Entry {
        key,
        evdev,
        windows,
        mac,
        label,
    }
}

const fn kb(usage: u16) -> KeyUsage {
    KeyUsage::keyboard(usage)
}

const fn cc(usage: u16) -> KeyUsage {
    KeyUsage::consumer(usage)
}

/// Todas as teclas conhecidas, em ordem crescente de página e uso.
#[rustfmt::skip]
pub static ALL: &[Entry] = &[
    row(kb(0x04), Both(30), Both(win(0x1e, false)), Both(Virtual(0x00)), "A"),
    row(kb(0x05), Both(48), Both(win(0x30, false)), Both(Virtual(0x0b)), "B"),
    row(kb(0x06), Both(46), Both(win(0x2e, false)), Both(Virtual(0x08)), "C"),
    row(kb(0x07), Both(32), Both(win(0x20, false)), Both(Virtual(0x02)), "D"),
    row(kb(0x08), Both(18), Both(win(0x12, false)), Both(Virtual(0x0e)), "E"),
    row(kb(0x09), Both(33), Both(win(0x21, false)), Both(Virtual(0x03)), "F"),
    row(kb(0x0a), Both(34), Both(win(0x22, false)), Both(Virtual(0x05)), "G"),
    row(kb(0x0b), Both(35), Both(win(0x23, false)), Both(Virtual(0x04)), "H"),
    row(kb(0x0c), Both(23), Both(win(0x17, false)), Both(Virtual(0x22)), "I"),
    row(kb(0x0d), Both(36), Both(win(0x24, false)), Both(Virtual(0x26)), "J"),
    row(kb(0x0e), Both(37), Both(win(0x25, false)), Both(Virtual(0x28)), "K"),
    row(kb(0x0f), Both(38), Both(win(0x26, false)), Both(Virtual(0x25)), "L"),
    row(kb(0x10), Both(50), Both(win(0x32, false)), Both(Virtual(0x2e)), "M"),
    row(kb(0x11), Both(49), Both(win(0x31, false)), Both(Virtual(0x2d)), "N"),
    row(kb(0x12), Both(24), Both(win(0x18, false)), Both(Virtual(0x1f)), "O"),
    row(kb(0x13), Both(25), Both(win(0x19, false)), Both(Virtual(0x23)), "P"),
    row(kb(0x14), Both(16), Both(win(0x10, false)), Both(Virtual(0x0c)), "Q"),
    row(kb(0x15), Both(19), Both(win(0x13, false)), Both(Virtual(0x0f)), "R"),
    row(kb(0x16), Both(31), Both(win(0x1f, false)), Both(Virtual(0x01)), "S"),
    row(kb(0x17), Both(20), Both(win(0x14, false)), Both(Virtual(0x11)), "T"),
    row(kb(0x18), Both(22), Both(win(0x16, false)), Both(Virtual(0x20)), "U"),
    row(kb(0x19), Both(47), Both(win(0x2f, false)), Both(Virtual(0x09)), "V"),
    row(kb(0x1a), Both(17), Both(win(0x11, false)), Both(Virtual(0x0d)), "W"),
    row(kb(0x1b), Both(45), Both(win(0x2d, false)), Both(Virtual(0x07)), "X"),
    row(kb(0x1c), Both(21), Both(win(0x15, false)), Both(Virtual(0x10)), "Y"),
    row(kb(0x1d), Both(44), Both(win(0x2c, false)), Both(Virtual(0x06)), "Z"),
    row(kb(0x1e), Both(2), Both(win(0x02, false)), Both(Virtual(0x12)), "1"),
    row(kb(0x1f), Both(3), Both(win(0x03, false)), Both(Virtual(0x13)), "2"),
    row(kb(0x20), Both(4), Both(win(0x04, false)), Both(Virtual(0x14)), "3"),
    row(kb(0x21), Both(5), Both(win(0x05, false)), Both(Virtual(0x15)), "4"),
    row(kb(0x22), Both(6), Both(win(0x06, false)), Both(Virtual(0x17)), "5"),
    row(kb(0x23), Both(7), Both(win(0x07, false)), Both(Virtual(0x16)), "6"),
    row(kb(0x24), Both(8), Both(win(0x08, false)), Both(Virtual(0x1a)), "7"),
    row(kb(0x25), Both(9), Both(win(0x09, false)), Both(Virtual(0x1c)), "8"),
    row(kb(0x26), Both(10), Both(win(0x0a, false)), Both(Virtual(0x19)), "9"),
    row(kb(0x27), Both(11), Both(win(0x0b, false)), Both(Virtual(0x1d)), "0"),
    row(kb(0x28), Both(28), Both(win(0x1c, false)), Both(Virtual(0x24)), "Enter"),
    row(kb(0x29), Both(1), Both(win(0x01, false)), Both(Virtual(0x35)), "Esc"),
    row(kb(0x2a), Both(14), Both(win(0x0e, false)), Both(Virtual(0x33)), "Backspace"),
    row(kb(0x2b), Both(15), Both(win(0x0f, false)), Both(Virtual(0x30)), "Tab"),
    row(kb(0x2c), Both(57), Both(win(0x39, false)), Both(Virtual(0x31)), "Espaço"),
    row(kb(0x2d), Both(12), Both(win(0x0c, false)), Both(Virtual(0x1b)), "Hífen"),
    row(kb(0x2e), Both(13), Both(win(0x0d, false)), Both(Virtual(0x18)), "Igual"),
    row(kb(0x2f), Both(26), Both(win(0x1a, false)), Both(Virtual(0x21)), "Colchete esquerdo (´ no ABNT2)"),
    row(kb(0x30), Both(27), Both(win(0x1b, false)), Both(Virtual(0x1e)), "Colchete direito ([ no ABNT2)"),
    row(kb(0x31), Both(43), Both(win(0x2b, false)), Both(Virtual(0x2a)), "Barra invertida (] no ABNT2)"),
    row(kb(0x32), Alias(43), Alias(win(0x2b, false)), Alias(Virtual(0x2a)), "Cerquilha ISO"),
    row(kb(0x33), Both(39), Both(win(0x27, false)), Both(Virtual(0x29)), "Ponto e vírgula (Ç no ABNT2)"),
    row(kb(0x34), Both(40), Both(win(0x28, false)), Both(Virtual(0x27)), "Apóstrofo (~ no ABNT2)"),
    row(kb(0x35), Both(41), Both(win(0x29, false)), Both(Virtual(0x32)), "Crase (apóstrofo no ABNT2)"),
    row(kb(0x36), Both(51), Both(win(0x33, false)), Both(Virtual(0x2b)), "Vírgula"),
    row(kb(0x37), Both(52), Both(win(0x34, false)), Both(Virtual(0x2f)), "Ponto"),
    row(kb(0x38), Both(53), Both(win(0x35, false)), Both(Virtual(0x2c)), "Barra (; no ABNT2)"),
    row(kb(0x39), Both(58), Both(win(0x3a, false)), Both(Virtual(0x39)), "Caps Lock"),
    row(kb(0x3a), Both(59), Both(win(0x3b, false)), Both(Virtual(0x7a)), "F1"),
    row(kb(0x3b), Both(60), Both(win(0x3c, false)), Both(Virtual(0x78)), "F2"),
    row(kb(0x3c), Both(61), Both(win(0x3d, false)), Both(Virtual(0x63)), "F3"),
    row(kb(0x3d), Both(62), Both(win(0x3e, false)), Both(Virtual(0x76)), "F4"),
    row(kb(0x3e), Both(63), Both(win(0x3f, false)), Both(Virtual(0x60)), "F5"),
    row(kb(0x3f), Both(64), Both(win(0x40, false)), Both(Virtual(0x61)), "F6"),
    row(kb(0x40), Both(65), Both(win(0x41, false)), Both(Virtual(0x62)), "F7"),
    row(kb(0x41), Both(66), Both(win(0x42, false)), Both(Virtual(0x64)), "F8"),
    row(kb(0x42), Both(67), Both(win(0x43, false)), Both(Virtual(0x65)), "F9"),
    row(kb(0x43), Both(68), Both(win(0x44, false)), Both(Virtual(0x6d)), "F10"),
    row(kb(0x44), Both(87), Both(win(0x57, false)), Both(Virtual(0x67)), "F11"),
    row(kb(0x45), Both(88), Both(win(0x58, false)), Both(Virtual(0x6f)), "F12"),
    row(kb(0x46), Both(99), Both(win(0x37, true)), Alias(Virtual(0x69)), "Print Screen"),
    row(kb(0x47), Both(70), Both(win(0x46, false)), Alias(Virtual(0x6b)), "Scroll Lock"),
    row(kb(0x48), Both(119), Both(win(0x45, false)), Alias(Virtual(0x71)), "Pause"),
    row(kb(0x49), Both(110), Both(win(0x52, true)), Both(Virtual(0x72)), "Insert"),
    row(kb(0x4a), Both(102), Both(win(0x47, true)), Both(Virtual(0x73)), "Home"),
    row(kb(0x4b), Both(104), Both(win(0x49, true)), Both(Virtual(0x74)), "Page Up"),
    row(kb(0x4c), Both(111), Both(win(0x53, true)), Both(Virtual(0x75)), "Delete"),
    row(kb(0x4d), Both(107), Both(win(0x4f, true)), Both(Virtual(0x77)), "End"),
    row(kb(0x4e), Both(109), Both(win(0x51, true)), Both(Virtual(0x79)), "Page Down"),
    row(kb(0x4f), Both(106), Both(win(0x4d, true)), Both(Virtual(0x7c)), "Seta direita"),
    row(kb(0x50), Both(105), Both(win(0x4b, true)), Both(Virtual(0x7b)), "Seta esquerda"),
    row(kb(0x51), Both(108), Both(win(0x50, true)), Both(Virtual(0x7d)), "Seta para baixo"),
    row(kb(0x52), Both(103), Both(win(0x48, true)), Both(Virtual(0x7e)), "Seta para cima"),
    row(kb(0x53), Both(69), Both(win(0x45, true)), Both(Virtual(0x47)), "Num Lock"),
    row(kb(0x54), Both(98), Both(win(0x35, true)), Both(Virtual(0x4b)), "Numérico /"),
    row(kb(0x55), Both(55), Both(win(0x37, false)), Both(Virtual(0x43)), "Numérico *"),
    row(kb(0x56), Both(74), Both(win(0x4a, false)), Both(Virtual(0x4e)), "Numérico -"),
    row(kb(0x57), Both(78), Both(win(0x4e, false)), Both(Virtual(0x45)), "Numérico +"),
    row(kb(0x58), Both(96), Both(win(0x1c, true)), Both(Virtual(0x4c)), "Numérico Enter"),
    row(kb(0x59), Both(79), Both(win(0x4f, false)), Both(Virtual(0x53)), "Numérico 1"),
    row(kb(0x5a), Both(80), Both(win(0x50, false)), Both(Virtual(0x54)), "Numérico 2"),
    row(kb(0x5b), Both(81), Both(win(0x51, false)), Both(Virtual(0x55)), "Numérico 3"),
    row(kb(0x5c), Both(75), Both(win(0x4b, false)), Both(Virtual(0x56)), "Numérico 4"),
    row(kb(0x5d), Both(76), Both(win(0x4c, false)), Both(Virtual(0x57)), "Numérico 5"),
    row(kb(0x5e), Both(77), Both(win(0x4d, false)), Both(Virtual(0x58)), "Numérico 6"),
    row(kb(0x5f), Both(71), Both(win(0x47, false)), Both(Virtual(0x59)), "Numérico 7"),
    row(kb(0x60), Both(72), Both(win(0x48, false)), Both(Virtual(0x5b)), "Numérico 8"),
    row(kb(0x61), Both(73), Both(win(0x49, false)), Both(Virtual(0x5c)), "Numérico 9"),
    row(kb(0x62), Both(82), Both(win(0x52, false)), Both(Virtual(0x52)), "Numérico 0"),
    row(kb(0x63), Both(83), Both(win(0x53, false)), Both(Virtual(0x41)), "Numérico decimal"),
    row(kb(0x64), Both(86), Both(win(0x56, false)), Both(Virtual(0x0a)), "Tecla extra à esquerda do Z"),
    row(kb(0x65), Both(127), Both(win(0x5d, true)), Both(Virtual(0x6e)), "Menu de contexto"),
    row(kb(0x67), Both(117), Both(win(0x59, false)), Both(Virtual(0x51)), "Numérico ="),
    row(kb(0x68), Both(183), Both(win(0x64, false)), Both(Virtual(0x69)), "F13"),
    row(kb(0x69), Both(184), Both(win(0x65, false)), Both(Virtual(0x6b)), "F14"),
    row(kb(0x6a), Both(185), Both(win(0x66, false)), Both(Virtual(0x71)), "F15"),
    row(kb(0x6b), Both(186), Both(win(0x67, false)), Both(Virtual(0x6a)), "F16"),
    row(kb(0x6c), Both(187), Both(win(0x68, false)), Both(Virtual(0x40)), "F17"),
    row(kb(0x6d), Both(188), Both(win(0x69, false)), Both(Virtual(0x4f)), "F18"),
    row(kb(0x6e), Both(189), Both(win(0x6a, false)), Both(Virtual(0x50)), "F19"),
    row(kb(0x6f), Both(190), Both(win(0x6b, false)), Both(Virtual(0x5a)), "F20"),
    row(kb(0x70), Both(191), Both(win(0x6c, false)), Missing, "F21"),
    row(kb(0x71), Both(192), Both(win(0x6d, false)), Missing, "F22"),
    row(kb(0x72), Both(193), Both(win(0x6e, false)), Missing, "F23"),
    row(kb(0x73), Both(194), Both(win(0x76, false)), Missing, "F24"),
    row(kb(0x85), Both(121), Both(win(0x7e, false)), Both(Virtual(0x5f)), "Numérico ponto (ABNT2)"),
    row(kb(0x87), Both(89), Both(win(0x73, false)), Both(Virtual(0x5e)), "Barra e interrogação (ABNT2)"),
    row(kb(0x88), Both(93), Both(win(0x70, false)), Missing, "Katakana/Hiragana"),
    row(kb(0x89), Both(124), Both(win(0x7d, false)), Both(Virtual(0x5d)), "Iene"),
    row(kb(0x8a), Both(92), Both(win(0x79, false)), Missing, "Henkan"),
    row(kb(0x8b), Both(94), Both(win(0x7b, false)), Missing, "Muhenkan"),
    row(kb(0xe0), Both(29), Both(win(0x1d, false)), Both(Virtual(0x3b)), "Control esquerdo"),
    row(kb(0xe1), Both(42), Both(win(0x2a, false)), Both(Virtual(0x38)), "Shift esquerdo"),
    row(kb(0xe2), Both(56), Both(win(0x38, false)), Both(Virtual(0x3a)), "Alt esquerdo"),
    row(kb(0xe3), Both(125), Both(win(0x5b, true)), Both(Virtual(0x37)), "Super esquerdo"),
    row(kb(0xe4), Both(97), Both(win(0x1d, true)), Both(Virtual(0x3e)), "Control direito"),
    row(kb(0xe5), Both(54), Both(win(0x36, false)), Both(Virtual(0x3c)), "Shift direito"),
    row(kb(0xe6), Both(100), Both(win(0x38, true)), Both(Virtual(0x3d)), "AltGr / Alt direito"),
    row(kb(0xe7), Both(126), Both(win(0x5c, true)), Both(Virtual(0x36)), "Super direito"),
    row(cc(0x6f), Both(225), Missing, Both(Auxiliary(2)), "Aumentar brilho"),
    row(cc(0x70), Both(224), Missing, Both(Auxiliary(3)), "Reduzir brilho"),
    row(cc(0xb5), Both(163), Both(win(0x19, true)), Both(Auxiliary(17)), "Próxima faixa"),
    row(cc(0xb6), Both(165), Both(win(0x10, true)), Both(Auxiliary(18)), "Faixa anterior"),
    row(cc(0xb7), Both(166), Both(win(0x24, true)), Missing, "Parar mídia"),
    row(cc(0xcd), Both(164), Both(win(0x22, true)), Both(Auxiliary(16)), "Reproduzir ou pausar"),
    row(cc(0xe2), Both(113), Both(win(0x20, true)), Both(Auxiliary(7)), "Sem som"),
    row(cc(0xe9), Both(115), Both(win(0x30, true)), Both(Auxiliary(0)), "Aumentar volume"),
    row(cc(0xea), Both(114), Both(win(0x2e, true)), Both(Auxiliary(1)), "Reduzir volume"),
    row(cc(0x183), Both(171), Both(win(0x6d, true)), Missing, "Seleção de mídia"),
    row(cc(0x18a), Both(155), Both(win(0x6c, true)), Missing, "E-mail"),
    row(cc(0x192), Both(140), Both(win(0x21, true)), Missing, "Calculadora"),
    row(cc(0x194), Both(144), Both(win(0x6b, true)), Missing, "Este computador"),
    row(cc(0x221), Both(217), Both(win(0x65, true)), Missing, "Pesquisar"),
    row(cc(0x223), Both(172), Both(win(0x32, true)), Missing, "Página inicial"),
    row(cc(0x224), Both(158), Both(win(0x6a, true)), Missing, "Voltar no navegador"),
    row(cc(0x225), Both(159), Both(win(0x69, true)), Missing, "Avançar no navegador"),
    row(cc(0x227), Both(173), Both(win(0x67, true)), Missing, "Atualizar página"),
    row(cc(0x22a), Both(156), Both(win(0x66, true)), Missing, "Favoritos"),
];
