//! O que está pressionado, e se os aplicativos daqui viram descer.
//!
//! Duas garantias saem desta tabela, sem depender de quem decide o destino dos eventos: o que os
//! aplicativos viram descer eles veem subir, e o que não viram descer nunca aparece para eles pela
//! metade, nem como repetição.

use std::array::from_fn;
use std::sync::atomic::{AtomicU8, AtomicU16, AtomicU32, Ordering};

use kkvm_platform::{KeyUsage, Verdict};

/// Com o atraso e o ritmo mais lentos do sistema, uma tecla mantida repete dentro deste prazo, em
/// milissegundos. Passado ele, a soltura pode ter se perdido e não dá para afirmar que é repetição.
const REPEAT_LIMIT: u32 = 1_200;

const NATIVE: u16 = 256 + 1_024;
const BUTTONS: u16 = NATIVE + 256;
const SLOTS: usize = BUTTONS as usize + 16;

/// Lugar de uma tecla ou botão na tabela.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Slot(u16);

impl Slot {
    /// O Ctrl que o Windows inventa ao lado do AltGr. Não é um botão: só ocupa um lugar livre.
    pub const ALT_GR_CONTROL: Self = Self(BUTTONS);

    pub fn key(key: KeyUsage) -> Self {
        Self(match key.page {
            KeyUsage::KEYBOARD_PAGE => key.usage & 0xFF,
            _ => 256 + (key.usage & 0x3FF),
        })
    }

    /// Tecla sem equivalente, pelo código virtual.
    pub fn native(vk: u32) -> Self {
        Self(NATIVE + (vk & 0xFF) as u16)
    }

    /// Botão, na numeração HID, que começa em 1.
    pub fn button(button: u8) -> Self {
        Self(BUTTONS + u16::from(button & 0xF))
    }

    fn index(self) -> usize {
        usize::from(self.0)
    }
}

/// Situação de uma tecla ou botão.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum State {
    /// Solta.
    Up,
    /// O sistema diz que está pressionada, sem dizer por quem.
    Unknown,
    /// Pressionada, e os aplicativos daqui viram.
    Passed,
    /// Pressionada, e os aplicativos daqui não viram.
    Hidden,
    /// O destino a consumiu, mas os aplicativos daqui viram ou podem ter visto. A subida interessa
    /// aos dois.
    Delivered,
}

/// Escrita só pela thread do gancho. As outras podem ler.
pub(crate) struct Held {
    state: [AtomicU8; SLOTS],
    since: [AtomicU32; SLOTS],
    hidden: AtomicU32,
    /// Lugar da última descida.
    last: AtomicU16,
}

impl Held {
    pub fn new() -> Self {
        Self {
            state: from_fn(|_| AtomicU8::new(State::Up as u8)),
            since: from_fn(|_| AtomicU32::new(0)),
            hidden: AtomicU32::new(0),
            last: AtomicU16::new(0),
        }
    }

    pub fn state(&self, slot: Slot) -> State {
        match self.state[slot.index()].load(Ordering::Relaxed) {
            0 => State::Up,
            1 => State::Unknown,
            2 => State::Passed,
            3 => State::Hidden,
            _ => State::Delivered,
        }
    }

    /// Se resta algo que os aplicativos daqui não viram descer.
    pub fn any_hidden(&self) -> bool {
        self.hidden.load(Ordering::Acquire) != 0
    }

    pub fn set(&self, slot: Slot, state: State) {
        let before = self.state(slot);
        self.state[slot.index()].store(state as u8, Ordering::Relaxed);
        match (before == State::Hidden, state == State::Hidden) {
            (false, true) => self.hidden.fetch_add(1, Ordering::Release),
            (true, false) => self.hidden.fetch_sub(1, Ordering::Release),
            _ => 0,
        };
    }

    /// Descida no instante `time`, em milissegundos. `open` diz se o destino ainda decide; depois
    /// que o uso local voltou, ele só é avisado da cauda. `ask` recebe a informação de repetição.
    pub fn press(
        &self,
        slot: Slot,
        time: u32,
        open: bool,
        ask: impl FnOnce(Option<bool>) -> Verdict,
    ) -> Verdict {
        self.last.store(slot.0, Ordering::Relaxed);
        let before = self.state(slot);
        let gap = time.wrapping_sub(self.since[slot.index()].swap(time, Ordering::Relaxed));
        let repeat = match before {
            State::Up => Some(false),
            State::Unknown => None,
            State::Passed | State::Hidden | State::Delivered => {
                (gap <= REPEAT_LIMIT).then_some(true)
            }
        };
        let verdict = match before {
            State::Hidden if !open || repeat == Some(true) => {
                ask(repeat);
                Verdict::Swallow
            }
            _ if open => ask(repeat),
            _ => Verdict::Pass,
        };
        if repeat != Some(true) {
            self.set(
                slot,
                match verdict {
                    Verdict::Swallow => State::Hidden,
                    Verdict::Pass => State::Passed,
                },
            );
        }
        verdict
    }

    /// Subida. Acompanha a descida, diga o destino o que disser.
    pub fn lift(&self, slot: Slot, open: bool, ask: impl FnOnce() -> Verdict) -> Verdict {
        let before = self.state(slot);
        self.set(slot, State::Up);
        match before {
            State::Hidden => {
                ask();
                Verdict::Swallow
            }
            State::Delivered => {
                ask();
                Verdict::Pass
            }
            _ if !open => Verdict::Pass,
            State::Up => ask(),
            State::Unknown | State::Passed => {
                ask();
                Verdict::Pass
            }
        }
    }

    /// O sistema não esperou a resposta sobre a última descida e a entregou aos aplicativos. Agora
    /// eles precisam ver a subida.
    pub fn delivered(&self) {
        let slot = Slot(self.last.load(Ordering::Relaxed));
        if self.state(slot) == State::Hidden {
            self.set(slot, State::Delivered);
        }
    }

    /// Esquece o que sabia: enquanto a sessão esteve fora do alcance, solturas podem ter se perdido.
    pub fn forget(&self) {
        for slot in (0..SLOTS as u16).map(Slot) {
            match self.state(slot) {
                State::Up => {}
                State::Unknown | State::Passed => self.set(slot, State::Unknown),
                State::Hidden | State::Delivered => self.set(slot, State::Delivered),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Verdict::{Pass, Swallow};
    use kkvm_guard::{ExitCause, Gate, Rehearsal};
    use kkvm_platform::{DeviceError, Phase, Tap, TapState};
    use std::cell::Cell;

    const A: KeyUsage = KeyUsage::keyboard(0x04);
    const F8: KeyUsage = KeyUsage::keyboard(0x41);

    /// A tabela na frente da guarda verdadeira, como na captura.
    struct Bench {
        held: Held,
        gate: std::sync::Arc<Gate>,
        _reader: kkvm_guard::GateReader,
        open: Cell<bool>,
        now: Cell<u32>,
    }

    impl Bench {
        fn new() -> Self {
            let (gate, reader) = Gate::new(F8);
            Self {
                held: Held::new(),
                gate,
                _reader: reader,
                open: Cell::new(true),
                now: Cell::new(u32::MAX - 700),
            }
        }

        fn active() -> Self {
            let bench = Self::new();
            assert!(bench.gate.rehearse());
            bench.down(F8);
            bench.up(F8);
            assert_eq!(bench.gate.rehearsal(), Rehearsal::Proven);
            assert!(bench.gate.finish_rehearsal() && bench.gate.engage());
            bench
        }

        fn after(&self, ms: u32) -> &Self {
            self.now.set(self.now.get().wrapping_add(ms));
            self
        }

        fn down(&self, key: KeyUsage) -> Verdict {
            self.held
                .press(Slot::key(key), self.now.get(), self.open.get(), |repeat| {
                    self.gate.key(key, Phase::Down, repeat)
                })
        }

        fn up(&self, key: KeyUsage) -> Verdict {
            self.held.lift(Slot::key(key), self.open.get(), || {
                self.gate.key(key, Phase::Up, Some(false))
            })
        }
    }

    #[test]
    fn lugares_nao_se_misturam() {
        let mut slots = vec![Slot::ALT_GR_CONTROL.index()];
        slots.extend((0..=0xFF).map(|u| Slot::key(KeyUsage::keyboard(u)).index()));
        slots.extend((0..=0x3FF).map(|u| Slot::key(KeyUsage::consumer(u)).index()));
        slots.extend((0..=0xFF).map(|vk| Slot::native(vk).index()));
        slots.extend((1..=15).map(|b| Slot::button(b).index()));
        let total = slots.len();
        slots.sort_unstable();
        slots.dedup();
        assert_eq!(slots.len(), total);
        assert!(slots.iter().all(|s| *s < SLOTS));
    }

    #[test]
    fn repeticao_e_afirmada_so_quando_da_para_saber() {
        let held = Held::new();
        let slot = Slot::key(A);
        let seen = Cell::new(None);
        let press = |time| {
            held.press(slot, time, true, |repeat| {
                seen.set(repeat);
                Swallow
            });
            seen.get()
        };
        assert_eq!(press(100), Some(false));
        assert_eq!(press(1_100), Some(true), "atraso inicial mais longo");
        assert_eq!(press(1_130), Some(true));
        assert_eq!(press(2_400), None, "a soltura pode ter se perdido");
        held.lift(slot, true, || Swallow);
        assert_eq!(press(2_410), Some(false));
        held.set(slot, State::Unknown);
        assert_eq!(press(2_420), None, "já estava assim antes de começar");
    }

    #[test]
    fn saida_devolve_o_uso_local_e_consome_so_a_cauda() {
        let bench = Bench::active();
        assert_eq!(bench.down(A), Swallow);
        assert_eq!(bench.down(F8), Swallow);
        assert_eq!(bench.gate.exit_cause(), Some(ExitCause::ExitKey));
        bench.open.set(false);
        // A tecla mantida continua repetindo; os aplicativos daqui não podem ver.
        assert_eq!(bench.after(500).down(A), Swallow);
        assert_eq!(bench.after(30).down(A), Swallow);
        assert!(bench.held.any_hidden());
        // Tudo o que é novo já é local.
        let b = KeyUsage::keyboard(0x05);
        assert_eq!((bench.down(b), bench.up(b)), (Pass, Pass));
        assert_eq!((bench.up(A), bench.up(F8)), (Swallow, Swallow));
        assert!(!bench.held.any_hidden());
        assert!(bench.gate.tail_finished(), "a guarda acompanhou a cauda");
        assert_eq!((bench.down(A), bench.up(A)), (Pass, Pass));
    }

    #[test]
    fn devolver_o_uso_local_vence_a_guarda_ainda_ativa() {
        let bench = Bench::active();
        bench.open.set(false);
        assert_eq!((bench.down(A), bench.up(A)), (Pass, Pass));
        assert_eq!(bench.held.state(Slot::key(A)), State::Up);
    }

    #[test]
    fn tecla_vista_descer_e_vista_subir() {
        // Pressionada antes de começar: a guarda não a conhece, e a soltura pertence a este lado.
        let bench = Bench::active();
        bench.held.set(Slot::key(A), State::Passed);
        assert_eq!(bench.up(A), Pass);
        // Um destino que consome tudo não consegue prender a tecla.
        let held = Held::new();
        held.set(Slot::key(A), State::Passed);
        assert_eq!(held.press(Slot::key(A), 5, true, |_| Swallow), Swallow);
        assert_eq!(held.lift(Slot::key(A), true, || Swallow), Pass);
        // Nem um que deixa passar consegue mostrar metade.
        held.press(Slot::key(A), 9, true, |_| Swallow);
        assert_eq!(held.press(Slot::key(A), 10, true, |_| Pass), Swallow);
        assert_eq!(held.lift(Slot::key(A), true, || Pass), Swallow);
    }

    #[test]
    fn descida_entregue_por_demora_tem_subida() {
        let bench = Bench::active();
        assert_eq!(bench.down(A), Swallow);
        bench.held.delivered();
        bench.gate.state(TapState::Lost(DeviceError::Lost));
        bench.open.set(false);
        assert_eq!(bench.after(500).down(A), Pass, "os aplicativos já a viram");
        assert!(!bench.gate.tail_finished());
        assert_eq!(bench.up(A), Pass, "senão ela ficaria presa aqui");
        assert!(bench.gate.tail_finished(), "senão a guarda esperaria à toa");
        assert!(!bench.held.any_hidden());
        // O que os aplicativos já viam continua igual.
        bench.down(A);
        bench.held.delivered();
        assert_eq!(bench.up(A), Pass);
    }

    #[test]
    fn esquecer_nao_deixa_cauda_nem_afirma_nada() {
        let held = Held::new();
        let b = Slot::key(KeyUsage::keyboard(0x05));
        held.press(Slot::key(A), 0, true, |_| Swallow);
        held.press(Slot::button(1), 0, true, |_| Swallow);
        held.press(b, 0, true, |_| Pass);
        assert!(held.any_hidden());
        held.forget();
        assert!(!held.any_hidden());
        assert_eq!(held.state(Slot::key(F8)), State::Up);
        assert_eq!(held.state(b), State::Unknown);
        // Se a soltura ainda aparecer, ninguém fica sem ela.
        let told = Cell::new(false);
        let tell = || {
            told.set(true);
            Swallow
        };
        assert_eq!(held.lift(Slot::key(A), false, tell), Pass);
        assert!(told.get());
    }
}
