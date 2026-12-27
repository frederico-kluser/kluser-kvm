use std::time::Duration;

use serde::Serialize;

/// Amostras de tempo. Guarda todas, então os percentis são exatos.
#[derive(Clone, Debug, Default)]
pub struct Samples(Vec<Duration>);

/// Percentis em microssegundos, prontos para um relatório.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Summary {
    /// Quantidade de amostras.
    pub count: usize,
    /// Mediana.
    pub p50_us: f64,
    /// Percentil 95.
    pub p95_us: f64,
    /// Percentil 99.
    pub p99_us: f64,
    /// Maior valor.
    pub max_us: f64,
}

impl Samples {
    /// Acrescenta uma amostra.
    pub fn add(&mut self, sample: Duration) {
        self.0.push(sample);
    }

    /// Acrescenta todas as de outra coleção.
    pub fn extend(&mut self, other: &Self) {
        self.0.extend(&other.0);
    }

    /// Quantidade de amostras.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Se não há amostras.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Quantas passaram de um limite.
    pub fn above(&self, limit: Duration) -> usize {
        self.0.iter().filter(|s| **s > limit).count()
    }

    /// Resume. O percentil é a menor amostra que cobre a fração pedida.
    pub fn summary(&self) -> Summary {
        let mut sorted = self.0.clone();
        sorted.sort_unstable();
        let at = |fraction: f64| {
            let rank = (sorted.len() as f64 * fraction).ceil().max(1.0) as usize;
            sorted
                .get(rank - 1)
                .map_or(0.0, |d| d.as_nanos() as f64 / 1000.0)
        };
        Summary {
            count: sorted.len(),
            p50_us: at(0.50),
            p95_us: at(0.95),
            p99_us: at(0.99),
            max_us: at(1.0),
        }
    }
}

impl std::fmt::Display for Summary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "n={} p50={:.2} ms p95={:.2} ms p99={:.2} ms máx={:.2} ms",
            self.count,
            self.p50_us / 1000.0,
            self.p95_us / 1000.0,
            self.p99_us / 1000.0,
            self.max_us / 1000.0
        )
    }
}
