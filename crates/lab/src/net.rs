use std::cell::Cell;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::rc::Rc;
use std::time::Duration;

use crate::Rng;

/// Como a rede se comporta, em um sentido.
#[derive(Clone, Copy, Debug)]
pub struct Conditions {
    /// Atraso mínimo.
    pub delay: Duration,
    /// Atraso extra, sorteado por pacote de 0 até este valor. Causa reordenação.
    pub jitter: Duration,
    /// Fração de pacotes perdidos.
    pub loss: f64,
    /// Fração de pacotes entregues duas vezes.
    pub duplicate: f64,
    /// Vazão, em bits por segundo.
    pub bandwidth: Option<u64>,
    /// Maior espera na fila do gargalo antes de descartar.
    pub queue: Duration,
}

impl Default for Conditions {
    fn default() -> Self {
        Self {
            delay: Duration::from_micros(500),
            jitter: Duration::ZERO,
            loss: 0.0,
            duplicate: 0.0,
            bandwidth: None,
            queue: Duration::from_millis(100),
        }
    }
}

/// Até quando o gargalo está ocupado. Em um cabo cada sentido tem o seu. No Wi-Fi os dois dividem o ar, e aqui também
/// a fila: é o pior caso para quem envia pouco.
#[derive(Clone, Debug, Default)]
pub struct Medium(Rc<Cell<Duration>>);

/// Um sentido de uma rede simulada.
pub struct Net<T> {
    conditions: Conditions,
    rng: Rng,
    flying: BinaryHeap<Reverse<Flight<T>>>,
    medium: Medium,
    order: u64,
    /// Pacotes perdidos.
    pub lost: u64,
    /// Pacotes entregues.
    pub delivered: u64,
}

struct Flight<T> {
    at: Duration,
    order: u64,
    item: T,
}

impl<T> PartialEq for Flight<T> {
    fn eq(&self, other: &Self) -> bool {
        (self.at, self.order) == (other.at, other.order)
    }
}
impl<T> Eq for Flight<T> {}
impl<T> PartialOrd for Flight<T> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl<T> Ord for Flight<T> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.at, self.order).cmp(&(other.at, other.order))
    }
}

impl<T: Clone> Net<T> {
    /// Rede com semente.
    pub fn new(seed: u64, conditions: Conditions) -> Self {
        Self {
            conditions,
            rng: Rng::new(seed),
            flying: BinaryHeap::new(),
            medium: Medium::default(),
            order: 0,
            lost: 0,
            delivered: 0,
        }
    }

    /// Muda o comportamento daqui em diante.
    pub fn set(&mut self, conditions: Conditions) {
        self.conditions = conditions;
    }

    /// Passa a dividir o gargalo com quem mais usa este meio.
    pub fn share(&mut self, medium: &Medium) {
        self.medium = medium.clone();
    }

    /// Quanto um pacote que chegasse agora ao gargalo esperaria na fila.
    pub fn backlog(&self, now: Duration) -> Duration {
        self.medium.0.get().saturating_sub(now)
    }

    /// Envia um pacote de `size` bytes.
    pub fn send(&mut self, now: Duration, size: usize, item: T) {
        let c = self.conditions;
        let mut leaves = now;
        if let Some(rate) = c.bandwidth {
            let wait = self.backlog(now);
            if wait > c.queue {
                self.lost += 1;
                return;
            }
            // 28 bytes de IPv4 e UDP por pacote.
            leaves = now + wait + Duration::from_secs_f64((size + 28) as f64 * 8.0 / rate as f64);
            self.medium.0.set(leaves);
        }
        if self.rng.chance(c.loss) {
            self.lost += 1;
            return;
        }
        let copies = 1 + u32::from(self.rng.chance(c.duplicate));
        for _ in 0..copies {
            let extra = Duration::from_nanos(self.rng.below(c.jitter.as_nanos() as u64 + 1));
            self.order += 1;
            self.flying.push(Reverse(Flight {
                at: leaves + c.delay + extra,
                order: self.order,
                item: item.clone(),
            }));
        }
    }

    /// Quando chega o próximo pacote.
    pub fn next_arrival(&self) -> Option<Duration> {
        self.flying.peek().map(|f| f.0.at)
    }

    /// Entrega um pacote que já chegou.
    pub fn receive(&mut self, now: Duration) -> Option<T> {
        if self.next_arrival()? > now {
            return None;
        }
        self.delivered += 1;
        self.flying.pop().map(|f| f.0.item)
    }

    /// Descarta tudo o que está no caminho.
    pub fn clear(&mut self) {
        self.lost += self.flying.len() as u64;
        self.flying.clear();
    }
}
