//! Teclado do macOS: do evento do sistema para a tecla física, e de volta para as flags.

use kkvm_input_map::{MacKey, from_mac};
use kkvm_platform::{KeyUsage, Phase, Tap, Verdict};

/// Caps Lock, que o sistema trata como trava e não como tecla mantida.
pub(crate) const CAPS_LOCK: KeyUsage = KeyUsage::keyboard(0x39);
/// Código virtual de Caps Lock.
pub(crate) const CAPS_CODE: u16 = 0x39;

/// Bits públicos de `CGEventFlags`.
pub(crate) mod flags {
    pub(crate) const CAPS: u64 = 0x1_0000;
    pub(crate) const SHIFT: u64 = 0x2_0000;
    pub(crate) const CONTROL: u64 = 0x4_0000;
    pub(crate) const OPTION: u64 = 0x8_0000;
    pub(crate) const COMMAND: u64 = 0x10_0000;
    pub(crate) const NUMPAD: u64 = 0x20_0000;
    pub(crate) const HELP: u64 = 0x40_0000;
    pub(crate) const FN: u64 = 0x80_0000;
}

/// Modificadores: código virtual, bit da classe e bit do lado (`NX_DEVICE*KEYMASK`), na ordem dos
/// usos HID a partir de `0xE0`.
const MODIFIERS: [(u16, u64, u64); 8] = [
    (0x3B, flags::CONTROL, 0x0001),
    (0x38, flags::SHIFT, 0x0002),
    (0x3A, flags::OPTION, 0x0020),
    (0x37, flags::COMMAND, 0x0008),
    (0x3E, flags::CONTROL, 0x2000),
    (0x3C, flags::SHIFT, 0x0004),
    (0x3D, flags::OPTION, 0x0040),
    (0x36, flags::COMMAND, 0x0010),
];

/// Todos os bits de lado.
pub(crate) const SIDES: u64 = 0x207F;

/// Marcas que a própria tecla leva, como o sistema as põe: Fn nas de função e de navegação, teclado
/// numérico nas dele, e as duas nas setas.
///
/// As do evento recém-criado não servem. O sistema copia para ele o estado da sessão, e o Fn deixado
/// por uma seta ou por F8 faria das letras seguintes atalhos do sistema.
pub(crate) fn marks(code: u16) -> u64 {
    match code {
        0x7B..=0x7E => flags::FN | flags::NUMPAD,
        0x72 => flags::FN | flags::HELP,
        // F1 a F19, Clear, Home, End, as de página e apagar à frente.
        0x40
        | 0x47
        | 0x4F
        | 0x50
        | 0x60..=0x65
        | 0x67
        | 0x69..=0x6B
        | 0x6D
        | 0x6F
        | 0x71
        | 0x73..=0x7A => flags::FN,
        0x41 | 0x43 | 0x45 | 0x4B | 0x4C | 0x4E | 0x51..=0x59 | 0x5B | 0x5C => flags::NUMPAD,
        _ => 0,
    }
}

/// Se o modificador desceu ou subiu, pelas flags do evento e não pela ordem de chegada. Um evento
/// perdido não inverte os seguintes.
fn modifier_phase(code: u16, event_flags: u64) -> Option<Phase> {
    let &(_, class, side) = MODIFIERS.iter().find(|m| m.0 == code)?;
    let sides = MODIFIERS
        .iter()
        .filter(|m| m.1 == class)
        .fold(0, |bits, m| bits | m.2);
    // Fontes sintéticas podem informar só a classe.
    let down = if event_flags & sides == 0 {
        event_flags & class != 0
    } else {
        event_flags & side != 0
    };
    Some(if down { Phase::Down } else { Phase::Up })
}

/// Evento de teclado do sistema.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyEvent {
    /// `keyDown`.
    Down { code: u16, repeat: bool },
    /// `keyUp`.
    Up { code: u16 },
    /// `flagsChanged`.
    Flags { code: u16, flags: u64 },
    /// Tecla auxiliar: `data1` de um evento do sistema de subtipo 8.
    Auxiliary { data: i64 },
}

/// O que um evento significa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Key {
    Edge {
        key: KeyUsage,
        phase: Phase,
        repeat: bool,
    },
    /// Caps Lock só avisa que a trava mudou: vale por uma descida e uma subida.
    Toggle,
    /// Tecla sem equivalente no mapa comum.
    Unmapped,
}

impl KeyEvent {
    pub(crate) fn decode(self) -> Key {
        let (code, phase, repeat) = match self {
            KeyEvent::Down { code, repeat } => (MacKey::Virtual(code), Phase::Down, repeat),
            KeyEvent::Up { code } => (MacKey::Virtual(code), Phase::Up, false),
            KeyEvent::Flags {
                code: CAPS_CODE, ..
            } => return Key::Toggle,
            KeyEvent::Flags { code, flags } => match modifier_phase(code, flags) {
                Some(phase) => (MacKey::Virtual(code), phase, false),
                // Fn e o que mais mudar as flags sem ser modificador comum.
                None => return Key::Unmapped,
            },
            KeyEvent::Auxiliary { data } => {
                let phase = match (data >> 8) & 0xFF {
                    0x0A => Phase::Down,
                    0x0B => Phase::Up,
                    _ => return Key::Unmapped,
                };
                let Ok(code) = u8::try_from((data >> 16) & 0xFFFF) else {
                    return Key::Unmapped;
                };
                (MacKey::Auxiliary(code), phase, data & 1 != 0)
            }
        };
        match from_mac(code) {
            Some(key) => Key::Edge { key, phase, repeat },
            None => Key::Unmapped,
        }
    }
}

impl Key {
    /// Entrega a `tap` e devolve se o evento deve ser consumido.
    pub(crate) fn deliver(self, tap: &dyn Tap) -> Verdict {
        match self {
            Key::Edge { key, phase, repeat } => tap.key(key, phase, Some(repeat)),
            Key::Toggle => {
                let down = tap.key(CAPS_LOCK, Phase::Down, Some(false));
                let up = tap.key(CAPS_LOCK, Phase::Up, Some(false));
                if down == Verdict::Swallow || up == Verdict::Swallow {
                    Verdict::Swallow
                } else {
                    Verdict::Pass
                }
            }
            Key::Unmapped => tap.unmapped(),
        }
    }
}

/// Modificadores que **nós** seguramos em quem recebe.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Modifiers(u8);

impl Modifiers {
    /// Registra um modificador. Devolve falso se a tecla não é um.
    pub(crate) fn set(&mut self, key: KeyUsage, phase: Phase) -> bool {
        if !key.is_modifier() {
            return false;
        }
        let bit = 1 << (key.usage - 0xE0);
        match phase {
            Phase::Down => self.0 |= bit,
            Phase::Up => self.0 &= !bit,
        }
        true
    }

    /// Flags de um evento nosso. O que a pessoa segura no teclado de quem recebe não entra.
    pub(crate) fn flags(self) -> u64 {
        MODIFIERS
            .iter()
            .enumerate()
            .filter(|(i, _)| self.0 & (1 << i) != 0)
            .fold(0, |bits, (_, m)| bits | m.1 | m.2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kkvm_input_map::to_mac;
    use kkvm_platform::{ScrollUnit, TapState};
    use std::sync::Mutex;

    fn flags_event(code: u16, flags: u64) -> Key {
        KeyEvent::Flags { code, flags }.decode()
    }

    fn edge(usage: u16, phase: Phase) -> Key {
        Key::Edge {
            key: KeyUsage::keyboard(usage),
            phase,
            repeat: false,
        }
    }

    #[test]
    fn a_tabela_de_modificadores_bate_com_o_mapa_comum() {
        for (usage, (code, _, _)) in (0xE0..).zip(MODIFIERS) {
            assert_eq!(
                to_mac(KeyUsage::keyboard(usage)),
                Some(MacKey::Virtual(code))
            );
        }
        assert_eq!(to_mac(CAPS_LOCK), Some(MacKey::Virtual(CAPS_CODE)));
        assert_eq!(MODIFIERS.iter().fold(0, |b, m| b | m.2), SIDES);
    }

    #[test]
    fn os_dois_shifts_sao_distinguidos_pelo_lado() {
        let (left, right) = (0x2_0002, 0x2_0004);
        assert_eq!(flags_event(0x38, left), edge(0xE1, Phase::Down));
        assert_eq!(flags_event(0x3C, left | right), edge(0xE5, Phase::Down));
        // O esquerdo sobe com o direito ainda mantido: a classe continua ligada.
        assert_eq!(flags_event(0x38, right), edge(0xE1, Phase::Up));
        assert_eq!(flags_event(0x3C, 0), edge(0xE5, Phase::Up));
    }

    #[test]
    fn um_evento_perdido_nao_inverte_os_seguintes() {
        // A descida se perdeu. A subida continua sendo subida.
        assert_eq!(flags_event(0x3B, 0), edge(0xE0, Phase::Up));
        // Duas descidas seguidas continuam sendo descidas.
        assert_eq!(flags_event(0x3B, 0x4_0001), edge(0xE0, Phase::Down));
        assert_eq!(flags_event(0x3B, 0x4_0001), edge(0xE0, Phase::Down));
    }

    #[test]
    fn fonte_que_so_informa_a_classe_tambem_serve() {
        assert_eq!(flags_event(0x37, flags::COMMAND), edge(0xE3, Phase::Down));
        assert_eq!(flags_event(0x36, 0), edge(0xE7, Phase::Up));
    }

    #[test]
    fn fn_e_teclas_desconhecidas_sao_contadas_e_nunca_trocadas() {
        assert_eq!(flags_event(0x3F, flags::FN), Key::Unmapped);
        let unknown = KeyEvent::Down {
            code: 0x7F,
            repeat: false,
        };
        assert_eq!(unknown.decode(), Key::Unmapped);
        for data in [0x63_0A00, 0x10_0C00, 0x110_0A00] {
            assert_eq!(KeyEvent::Auxiliary { data }.decode(), Key::Unmapped);
        }
    }

    #[test]
    fn f8_de_midia_chega_como_reproduzir_e_nao_como_f8() {
        let f8 = KeyEvent::Down {
            code: 0x64,
            repeat: false,
        };
        assert_eq!(f8.decode(), edge(0x41, Phase::Down));
        for (data, phase, repeat) in [
            (0x10_0A00, Phase::Down, false),
            (0x10_0A01, Phase::Down, true),
            (0x10_0B00, Phase::Up, false),
        ] {
            assert_eq!(
                KeyEvent::Auxiliary { data }.decode(),
                Key::Edge {
                    key: KeyUsage::consumer(0xCD),
                    phase,
                    repeat
                }
            );
        }
    }

    struct Recorder(Mutex<Vec<(KeyUsage, Phase, Option<bool>)>>, Verdict);

    impl Tap for Recorder {
        fn key(&self, key: KeyUsage, phase: Phase, repeat: Option<bool>) -> Verdict {
            self.0.lock().unwrap().push((key, phase, repeat));
            // Só a descida é consumida: basta para o evento inteiro.
            if phase == Phase::Down {
                self.1
            } else {
                Verdict::Pass
            }
        }
        fn button(&self, _: u8, _: Phase) -> Verdict {
            Verdict::Pass
        }
        fn motion(&self, _: i32, _: i32) -> Verdict {
            Verdict::Pass
        }
        fn scroll(&self, _: i32, _: i32, _: ScrollUnit) -> Verdict {
            Verdict::Pass
        }
        fn unmapped(&self) -> Verdict {
            Verdict::Pass
        }
        fn state(&self, _: TapState) {}
    }

    #[test]
    fn caps_lock_vira_descida_e_subida() {
        for verdict in [Verdict::Swallow, Verdict::Pass] {
            let tap = Recorder(Mutex::default(), verdict);
            for state in [flags::CAPS, 0] {
                let event = KeyEvent::Flags {
                    code: CAPS_CODE,
                    flags: state,
                };
                assert_eq!(event.decode().deliver(&tap), verdict);
            }
            let toggle = [
                (CAPS_LOCK, Phase::Down, Some(false)),
                (CAPS_LOCK, Phase::Up, Some(false)),
            ];
            assert_eq!(*tap.0.lock().unwrap(), [toggle, toggle].concat());
        }
    }

    #[test]
    fn flags_aplicadas_saem_so_do_que_nos_seguramos() {
        let mut held = Modifiers::default();
        assert!(!held.set(KeyUsage::keyboard(0x04), Phase::Down));
        assert!(held.set(KeyUsage::keyboard(0xE1), Phase::Down));
        assert!(held.set(KeyUsage::keyboard(0xE5), Phase::Down));
        assert_eq!(held.flags(), flags::SHIFT | 0x2 | 0x4);
        assert!(held.set(KeyUsage::keyboard(0xE1), Phase::Up));
        assert_eq!(held.flags(), flags::SHIFT | 0x4);
        assert!(held.set(KeyUsage::keyboard(0xE5), Phase::Up));
        assert_eq!(held.flags(), 0);
    }

    #[test]
    fn todo_modificador_aplicado_volta_igual_na_captura() {
        for usage in 0xE0..=0xE7u16 {
            let key = KeyUsage::keyboard(usage);
            let Some(MacKey::Virtual(code)) = to_mac(key) else {
                panic!("modificador sem código");
            };
            let mut held = Modifiers::default();
            for phase in [Phase::Down, Phase::Up] {
                held.set(key, phase);
                assert_eq!(flags_event(code, held.flags()), edge(usage, phase));
            }
        }
    }
}
