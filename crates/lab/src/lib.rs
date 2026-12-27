//! Bancada de ensaio. Nada aqui entra no programa instalado.
//!
//! Tudo é determinístico: a mesma semente produz os mesmos eventos, as mesmas perdas e os mesmos
//! números. O tempo é virtual, então uma hora de sessão roda em segundos e não depende da máquina.
//! O método está em `docs/medicao.md`.

#![forbid(unsafe_code)]

mod clock;
mod desk;
mod load;
mod net;
mod report;
pub mod scene;
mod stats;

pub use clock::{Calibration, Exchange, Verdict};
pub use desk::{Desk, Seen};
pub use load::{Action, Load, Profile};
pub use net::{Conditions, Medium, Net};
pub use report::{Line, Report};
pub use stats::{Samples, Summary};

/// Gerador pseudoaleatório pequeno e estável entre versões (SplitMix64).
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    /// Gerador com semente.
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn step(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ z >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ z >> 27).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ z >> 31
    }

    /// Número entre 0 e `limit`, sem incluir `limit`. Zero se `limit` for zero.
    pub fn below(&mut self, limit: u64) -> u64 {
        if limit == 0 { 0 } else { self.step() % limit }
    }

    /// Verdadeiro com a probabilidade dada.
    pub fn chance(&mut self, probability: f64) -> bool {
        ((self.step() >> 11) as f64) < probability * (1u64 << 53) as f64
    }
}
