use std::time::Duration;

use serde::Serialize;

use crate::Summary;

/// Uma troca para comparar dois relógios. Cada valor é a leitura do relógio de quem marcou.
#[derive(Clone, Copy, Debug)]
pub struct Exchange {
    /// Saída, no relógio local.
    pub sent: Duration,
    /// Chegada, no relógio remoto.
    pub remote_received: Duration,
    /// Resposta, no relógio remoto.
    pub remote_sent: Duration,
    /// Chegada da resposta, no relógio local.
    pub received: Duration,
}

impl Exchange {
    fn round_trip(&self) -> i128 {
        let total = self.received.as_nanos() as i128 - self.sent.as_nanos() as i128;
        let held = self.remote_sent.as_nanos() as i128 - self.remote_received.as_nanos() as i128;
        total - held
    }

    /// Quanto o relógio remoto está à frente, supondo ida e volta iguais.
    fn offset(&self) -> i128 {
        let ahead = self.remote_received.as_nanos() as i128 - self.sent.as_nanos() as i128;
        let behind = self.received.as_nanos() as i128 - self.remote_sent.as_nanos() as i128;
        (ahead - behind) / 2
    }
}

/// Relação entre dois relógios, medida antes e depois do ensaio.
///
/// Sem ela não existe medida em um só sentido entre duas máquinas: metade da ida e volta não é uma
/// amostra.
#[derive(Clone, Copy, Debug)]
pub struct Calibration {
    offset: i128,
    uncertainty: Duration,
}

/// Resultado de comparar um percentil com um limite.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    /// Cabe no limite mesmo somando a incerteza.
    Approved,
    /// Passa do limite mesmo descontando a incerteza.
    Rejected,
    /// A incerteza não permite dizer.
    Inconclusive,
}

impl Calibration {
    /// Calcula a partir de trocas feitas antes e depois. `None` se faltar um dos lados.
    ///
    /// A troca mais rápida é a que sofreu menos fila. O erro possível é metade dela, para o caso de
    /// todo o atraso estar em um só sentido, mais o quanto os relógios se afastaram no ensaio.
    pub fn between(before: &[Exchange], after: &[Exchange]) -> Option<Self> {
        let best = |set: &[Exchange]| {
            set.iter()
                .filter(|e| e.round_trip() >= 0)
                .min_by_key(|e| e.round_trip())
                .map(|e| (e.offset(), e.round_trip()))
        };
        let (first, first_trip) = best(before)?;
        let (last, last_trip) = best(after)?;
        let drift = (first - last).unsigned_abs();
        let error = first_trip.max(last_trip) as u128 / 2 + drift / 2;
        Some(Self {
            offset: (first + last) / 2,
            uncertainty: Duration::from_nanos(error as u64),
        })
    }

    /// Maior erro de uma medida em um só sentido.
    pub fn uncertainty(&self) -> Duration {
        self.uncertainty
    }

    /// Tempo entre um instante local e um remoto. `None` se der negativo além do erro possível.
    pub fn one_way(&self, sent: Duration, remote_received: Duration) -> Option<Duration> {
        let elapsed = remote_received.as_nanos() as i128 - self.offset - sent.as_nanos() as i128;
        (elapsed >= -(self.uncertainty.as_nanos() as i128))
            .then(|| Duration::from_nanos(elapsed.max(0) as u64))
    }

    /// Compara um percentil com o limite. Sem calibração, uma medida em um só sentido é inconclusiva.
    pub fn judge(calibration: Option<&Self>, percentile_us: f64, limit: Duration) -> Verdict {
        let Some(calibration) = calibration else {
            return Verdict::Inconclusive;
        };
        let error = calibration.uncertainty.as_nanos() as f64 / 1000.0;
        let limit = limit.as_nanos() as f64 / 1000.0;
        if percentile_us + error <= limit {
            Verdict::Approved
        } else if percentile_us - error > limit {
            Verdict::Rejected
        } else {
            Verdict::Inconclusive
        }
    }

    /// Atalho para o percentil 95 de um resumo.
    pub fn judge_p95(calibration: Option<&Self>, summary: &Summary, limit: Duration) -> Verdict {
        Self::judge(calibration, summary.p95_us, limit)
    }
}
