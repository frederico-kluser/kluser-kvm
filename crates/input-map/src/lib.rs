//! Identidade física das teclas.
//!
//! Só trafega a **posição** da tecla, como uso USB HID. O caractere é decidido pelo layout de quem
//! recebe, então `ç`, acentos e AltGr funcionam sem tradução quando os dois lados usam o mesmo
//! layout. Uma tecla sem equivalente em algum sistema devolve `None`: quem chama informa a falta,
//! e nada é trocado por outra tecla em silêncio.
//!
//! As tabelas e as divergências conhecidas estão explicadas em `docs/teclas.md`.

#![forbid(unsafe_code)]

mod table;

pub use kkvm_wire::KeyUsage;
pub use table::{ALL, Entry};

/// Bit que marca, nas tabelas, um scan code do conjunto 1 com prefixo `E0`.
pub const EXTENDED: u16 = 0xE000;

/// Código de tecla do macOS.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MacKey {
    /// Código virtual entregue por eventos de teclado.
    Virtual(u16),
    /// Tecla auxiliar (mídia, brilho), entregue como evento definido pelo sistema.
    Auxiliary(u8),
}

/// Scan code do conjunto 1, com a marca de tecla estendida separada.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WinKey {
    /// Código de um byte.
    pub scan: u8,
    /// Precedido por `E0`.
    pub extended: bool,
}

/// Como um código nativo se relaciona com o uso HID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code<T> {
    /// O sistema não tem esta tecla.
    Missing,
    /// Correspondência nos dois sentidos.
    Both(T),
    /// O sistema trata esta tecla como outra: serve para aplicar, não para identificar.
    Alias(T),
}

impl<T: Copy> Code<T> {
    /// Código a usar ao aplicar a tecla.
    pub fn to_native(self) -> Option<T> {
        match self {
            Code::Missing => None,
            Code::Both(v) | Code::Alias(v) => Some(v),
        }
    }

    /// Código que identifica a tecla ao capturar.
    pub fn from_native(self) -> Option<T> {
        match self {
            Code::Both(v) => Some(v),
            Code::Missing | Code::Alias(_) => None,
        }
    }
}

fn find(key: KeyUsage) -> Option<&'static Entry> {
    ALL.binary_search_by_key(&key, |e| e.key)
        .ok()
        .map(|i| &ALL[i])
}

/// Dados de uma tecla conhecida.
pub fn entry(key: KeyUsage) -> Option<&'static Entry> {
    find(key)
}

/// Código do Linux (`linux/input-event-codes.h`).
pub fn to_evdev(key: KeyUsage) -> Option<u16> {
    find(key)?.evdev.to_native()
}

/// Tecla a partir do código do Linux.
pub fn from_evdev(code: u16) -> Option<KeyUsage> {
    ALL.iter()
        .find(|e| e.evdev.from_native() == Some(code))
        .map(|e| e.key)
}

/// Código do X11, que é o do Linux deslocado em 8.
pub fn to_x11(key: KeyUsage) -> Option<u8> {
    u8::try_from(to_evdev(key)? + 8).ok()
}

/// Tecla a partir do código do X11.
pub fn from_x11(code: u8) -> Option<KeyUsage> {
    from_evdev(u16::from(code).checked_sub(8)?)
}

/// Scan code do Windows.
pub fn to_windows(key: KeyUsage) -> Option<WinKey> {
    find(key)?.windows.to_native()
}

/// Tecla a partir do scan code do Windows.
pub fn from_windows(code: WinKey) -> Option<KeyUsage> {
    ALL.iter()
        .find(|e| e.windows.from_native() == Some(code))
        .map(|e| e.key)
}

/// Código do macOS.
pub fn to_mac(key: KeyUsage) -> Option<MacKey> {
    find(key)?.mac.to_native()
}

/// Tecla a partir do código do macOS.
pub fn from_mac(code: MacKey) -> Option<KeyUsage> {
    ALL.iter()
        .find(|e| e.mac.from_native() == Some(code))
        .map(|e| e.key)
}

/// Nome em português para a interface.
pub fn label(key: KeyUsage) -> &'static str {
    find(key).map_or("tecla desconhecida", |e| e.label)
}

/// Botões na numeração HID, a partir de 1.
pub mod button {
    /// Principal.
    pub const LEFT: u8 = 1;
    /// Secundário.
    pub const RIGHT: u8 = 2;
    /// Roda.
    pub const MIDDLE: u8 = 3;
    /// Lateral, voltar.
    pub const BACK: u8 = 4;
    /// Lateral, avançar.
    pub const FORWARD: u8 = 5;

    /// Código do Linux.
    pub fn to_evdev(button: u8) -> Option<u32> {
        (LEFT..=8)
            .contains(&button)
            .then(|| 0x110 + u32::from(button) - 1)
    }

    /// Botão a partir do código do Linux.
    pub fn from_evdev(code: u32) -> Option<u8> {
        (0x110..0x118)
            .contains(&code)
            .then(|| (code - 0x110) as u8 + 1)
    }

    /// Número do X11, em que 4 a 7 são rolagem e meio e direito aparecem trocados.
    pub fn to_x11(button: u8) -> Option<u8> {
        match button {
            LEFT => Some(1),
            MIDDLE => Some(2),
            RIGHT => Some(3),
            BACK => Some(8),
            FORWARD => Some(9),
            _ => None,
        }
    }

    /// Botão a partir do número do X11. Rolagem devolve `None`.
    pub fn from_x11(code: u8) -> Option<u8> {
        match code {
            1 => Some(LEFT),
            2 => Some(MIDDLE),
            3 => Some(RIGHT),
            8 => Some(BACK),
            9 => Some(FORWARD),
            _ => None,
        }
    }

    /// Número do macOS, que começa em zero.
    pub fn to_mac(button: u8) -> Option<u32> {
        (LEFT..=super::MAX_MAC_BUTTON)
            .contains(&button)
            .then(|| u32::from(button) - 1)
    }

    /// Botão a partir do número do macOS.
    pub fn from_mac(code: u32) -> Option<u8> {
        let button = u8::try_from(code.checked_add(1)?).ok()?;
        (button <= super::MAX_MAC_BUTTON).then_some(button)
    }
}

/// O macOS aceita 32 botões; o protocolo limita a 16.
const MAX_MAC_BUTTON: u8 = kkvm_wire::MAX_BUTTON;

/// Entrada de quem controla e layout de quem recebe podem divergir. O aviso é mostrado antes de
/// armar; nada é remapeado sem pedido.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PhysicalLayout {
    /// 104 teclas, Enter de uma linha.
    Ansi,
    /// 105 teclas, com a tecla extra à esquerda do Z.
    Iso,
    /// 107 teclas, com `/?` ao lado do Shift direito e ponto no teclado numérico.
    Abnt2,
}

impl PhysicalLayout {
    /// Teclas que existem neste formato e podem faltar nos demais.
    pub fn distinctive(self) -> &'static [KeyUsage] {
        const EXTRA: KeyUsage = KeyUsage::keyboard(0x64);
        const RO: KeyUsage = KeyUsage::keyboard(0x87);
        const KP_COMMA: KeyUsage = KeyUsage::keyboard(0x85);
        match self {
            PhysicalLayout::Ansi => &[],
            PhysicalLayout::Iso => &[EXTRA],
            PhysicalLayout::Abnt2 => &[EXTRA, KP_COMMA, RO],
        }
    }

    /// Teclas de `self` que `other` não tem.
    pub fn missing_in(self, other: PhysicalLayout) -> impl Iterator<Item = KeyUsage> {
        self.distinctive()
            .iter()
            .copied()
            .filter(move |k| !other.distinctive().contains(k))
    }
}
