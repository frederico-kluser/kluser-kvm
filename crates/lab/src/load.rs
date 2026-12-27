use std::time::Duration;

use kkvm_wire::{KeyUsage, Phase};

use crate::Rng;

/// Ação sintética.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Tecla.
    Key(KeyUsage, Phase),
    /// Botão do mouse, de 1 a 5.
    Button(u8, Phase),
    /// Movimento relativo, em pixels.
    Move(i32, i32),
    /// Rolagem vertical, em entalhes.
    Scroll(i32),
}

/// Tipo de carga.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    /// Digitação contínua, com maiúsculas e atalhos.
    Typing,
    /// Mouse a uma taxa fixa, em eventos por segundo.
    Mouse(u32),
    /// Mouse, cliques, arrastes, rolagem e teclas ao mesmo tempo.
    Mixed,
}

/// Gera ações com instantes. A mesma semente dá a mesma sequência, e toda descida tem sua subida.
pub struct Load {
    profile: Profile,
    rng: Rng,
    now: Duration,
    next_move: Duration,
    next_edge: Duration,
    /// O que está pressionado, com o instante de soltar.
    held: Vec<(Duration, Action)>,
}

const LETTERS: std::ops::RangeInclusive<u16> = 0x04..=0x1D;
const SHIFT: u16 = 0xE1;
const CONTROL: u16 = 0xE0;

fn key(usage: u16, phase: Phase) -> Action {
    Action::Key(KeyUsage { page: 7, usage }, phase)
}

impl Load {
    /// Carga com semente.
    pub fn new(profile: Profile, seed: u64) -> Self {
        Self {
            profile,
            rng: Rng::new(seed),
            now: Duration::ZERO,
            next_move: Duration::ZERO,
            next_edge: Duration::from_millis(20),
            held: Vec::new(),
        }
    }

    fn mouse_rate(&self) -> Option<u32> {
        match self.profile {
            Profile::Typing => None,
            Profile::Mouse(rate) => Some(rate.max(1)),
            Profile::Mixed => Some(1000),
        }
    }

    /// Solta tudo o que ainda está pressionado. Use ao encerrar a carga.
    pub fn finish(&mut self) -> Vec<(Duration, Action)> {
        let mut held = std::mem::take(&mut self.held);
        held.sort_by_key(|(at, _)| *at);
        held
    }

    fn press(&mut self, down: Action, up: Action, hold: Duration) -> Action {
        // Nada é pressionado de novo antes de ser solto.
        self.held.push((self.now + hold, up));
        down
    }

    fn is_held(&self, action: Action) -> bool {
        self.held.iter().any(|(_, a)| *a == action)
    }
}

impl Iterator for Load {
    type Item = (Duration, Action);

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let release = self
                .held
                .iter()
                .enumerate()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(i, (at, _))| (i, *at));
            let edges = !matches!(self.profile, Profile::Mouse(_));
            let mut at = Duration::MAX;
            if self.mouse_rate().is_some() {
                at = at.min(self.next_move);
            }
            if edges {
                at = at.min(self.next_edge);
            }
            if let Some((index, when)) = release
                && when <= at
            {
                self.now = when;
                return Some((when, self.held.swap_remove(index).1));
            }
            self.now = at;
            if let Some(rate) = self.mouse_rate()
                && at == self.next_move
            {
                self.next_move += Duration::from_secs(1) / rate;
                let step = |rng: &mut Rng| rng.below(9) as i32 - 4;
                let (dx, dy) = (step(&mut self.rng), step(&mut self.rng));
                return Some((at, Action::Move(dx, dy)));
            }
            self.next_edge += Duration::from_millis(30 + self.rng.below(90));
            let hold = Duration::from_millis(25 + self.rng.below(80));
            let kind = if self.profile == Profile::Mixed {
                self.rng.below(4)
            } else {
                0
            };
            let (down, up) = match kind {
                1 => {
                    let button = 1 + self.rng.below(3) as u8;
                    (
                        Action::Button(button, Phase::Down),
                        Action::Button(button, Phase::Up),
                    )
                }
                2 => return Some((at, Action::Scroll(self.rng.below(7) as i32 - 3))),
                _ => {
                    let usage = match self.rng.below(12) {
                        0 => SHIFT,
                        1 => CONTROL,
                        _ => LETTERS.start() + self.rng.below(26) as u16,
                    };
                    (key(usage, Phase::Down), key(usage, Phase::Up))
                }
            };
            if self.is_held(up) {
                continue;
            }
            return Some((at, self.press(down, up, hold)));
        }
    }
}
