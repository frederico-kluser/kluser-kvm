//! P03: ida e volta da identidade física por formato e por sistema.

use std::collections::HashSet;

use kkvm_input_map::*;

fn number(text: &str) -> u16 {
    text.strip_prefix("0x").map_or_else(
        || text.parse().unwrap(),
        |h| u16::from_str_radix(h, 16).unwrap(),
    )
}

fn win(code: u16) -> WinKey {
    WinKey {
        scan: code as u8,
        extended: code & EXTENDED == EXTENDED,
    }
}

/// Confere uma coluna: `-` ausente, `~x` só para aplicar, `x` nos dois sentidos.
fn check<T: Copy + PartialEq + std::fmt::Debug>(
    cell: &str,
    key: KeyUsage,
    make: impl Fn(u16) -> T,
    to: impl Fn(KeyUsage) -> Option<T>,
    from: impl Fn(T) -> Option<KeyUsage>,
) {
    if cell == "-" {
        assert_eq!(to(key), None, "{key:?} não deveria existir");
        return;
    }
    let alias = cell.starts_with('~');
    let code = make(number(cell.trim_start_matches('~')));
    assert_eq!(to(key), Some(code), "{key:?} ao aplicar");
    if alias {
        assert_ne!(from(code), Some(key), "{key:?} é divergência documentada");
    } else {
        assert_eq!(from(code), Some(key), "{key:?} ao capturar");
    }
}

#[test]
fn vetores_abnt2_us_e_iso() {
    let files = [
        include_str!("../../../fixtures/layouts/abnt2.csv"),
        include_str!("../../../fixtures/layouts/us.csv"),
        include_str!("../../../fixtures/layouts/iso.csv"),
    ];
    let mut rows = 0;
    for file in files {
        for line in file.lines().skip(1) {
            let cells: Vec<&str> = line.splitn(5, ';').collect();
            let key = KeyUsage::keyboard(number(cells[0]));
            check(cells[1], key, |c| c, to_evdev, from_evdev);
            check(cells[2], key, win, to_windows, from_windows);
            check(cells[3], key, MacKey::Virtual, to_mac, from_mac);
            rows += 1;
        }
    }
    assert_eq!(rows, 35);
}

#[test]
fn tabela_ordenada_e_sem_ambiguidade() {
    assert!(
        ALL.windows(2).all(|w| w[0].key < w[1].key),
        "a busca binária depende da ordem"
    );
    let mut evdev = HashSet::new();
    let mut windows = HashSet::new();
    let mut mac = HashSet::new();
    for e in ALL {
        assert!(!e.label.is_empty());
        assert!(
            e.evdev.from_native().is_none_or(|c| evdev.insert(c)),
            "{}: Linux repetido",
            e.label
        );
        assert!(
            e.windows.from_native().is_none_or(|c| windows.insert(c)),
            "{}: Windows repetido",
            e.label
        );
        assert!(
            e.mac.from_native().is_none_or(|c| mac.insert(c)),
            "{}: macOS repetido",
            e.label
        );
    }
}

#[test]
fn toda_correspondencia_dupla_volta_a_mesma_tecla() {
    for e in ALL {
        if let Some(c) = e.evdev.from_native() {
            assert_eq!(from_evdev(c), Some(e.key));
            assert_eq!(to_evdev(e.key), Some(c));
        }
        if let Some(c) = e.windows.from_native() {
            assert_eq!(from_windows(c), Some(e.key));
        }
        if let Some(c) = e.mac.from_native() {
            assert_eq!(from_mac(c), Some(e.key));
        }
        if let Some(c) = to_x11(e.key).filter(|_| e.evdev.from_native().is_some()) {
            assert_eq!(from_x11(c), Some(e.key));
        }
    }
}

#[test]
fn tecla_sem_equivalente_e_informada_e_nao_trocada() {
    let f21 = KeyUsage::keyboard(0x70);
    assert_eq!(to_mac(f21), None);
    assert_eq!(to_evdev(KeyUsage::keyboard(0xA5)), None);
    assert_eq!(label(KeyUsage::keyboard(0xA5)), "tecla desconhecida");
    assert_eq!(from_evdev(0x2FF), None);
    assert_eq!(from_x11(3), None);
}

#[test]
fn modificadores_guardam_o_lado() {
    for usage in 0xE0..=0xE7 {
        let key = KeyUsage::keyboard(usage);
        assert!(key.is_modifier());
        for other in 0xE0..=0xE7 {
            let same = usage == other;
            let other = KeyUsage::keyboard(other);
            assert_eq!(to_evdev(key) == to_evdev(other), same);
            assert_eq!(to_windows(key) == to_windows(other), same);
            assert_eq!(to_mac(key) == to_mac(other), same);
        }
    }
    assert!(!KeyUsage::keyboard(0x04).is_modifier());
    assert!(
        !KeyUsage::consumer(0xE2).is_modifier(),
        "sem som não é modificador"
    );
}

#[test]
fn botoes_ida_e_volta() {
    for b in 1..=5 {
        assert_eq!(button::from_evdev(button::to_evdev(b).unwrap()), Some(b));
        assert_eq!(button::from_x11(button::to_x11(b).unwrap()), Some(b));
        assert_eq!(button::from_mac(button::to_mac(b).unwrap()), Some(b));
    }
    for scroll in 4..=7 {
        assert_eq!(
            button::from_x11(scroll),
            None,
            "no X11 estes números são rolagem"
        );
    }
    assert_eq!(button::to_evdev(0), None);
    assert_eq!(button::to_mac(17), None);
    assert_eq!(button::from_mac(u32::from(u8::MAX)), None);
}

#[test]
fn diferenca_entre_formatos_fisicos() {
    let missing = |a: PhysicalLayout, b| a.missing_in(b).map(label).collect::<Vec<_>>();
    assert!(missing(PhysicalLayout::Abnt2, PhysicalLayout::Abnt2).is_empty());
    assert!(missing(PhysicalLayout::Ansi, PhysicalLayout::Abnt2).is_empty());
    assert_eq!(missing(PhysicalLayout::Abnt2, PhysicalLayout::Iso).len(), 2);
    assert_eq!(
        missing(PhysicalLayout::Abnt2, PhysicalLayout::Ansi).len(),
        3
    );
}
