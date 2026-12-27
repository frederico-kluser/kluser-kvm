use std::collections::BTreeMap;
use std::fmt;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::{Samples, Summary, Verdict};

/// Resultado de um ensaio. Só tem configuração, contagens e percentis: não há campo onde caiba o que
/// foi digitado, apontado ou mostrado.
#[derive(Clone, Debug, Serialize)]
pub struct Report {
    /// Perfil medido.
    pub profile: String,
    /// Sistema e versão de cada ponta.
    pub systems: Vec<String>,
    /// O que mais alguém precisa saber para repetir.
    pub settings: BTreeMap<String, String>,
    /// Semente da carga e das falhas.
    pub seed: u64,
    /// Repetições independentes.
    pub trials: u32,
    /// Tempo descartado no começo de cada uma.
    pub warmup_ms: u64,
    /// Amostras descartadas, e não contadas nos percentis.
    pub discarded: u64,
    /// Quanto custa registrar uma amostra, nesta máquina.
    pub collector_ns: u64,
    /// Medidas.
    pub lines: Vec<Line>,
}

/// Uma medida e o limite dela.
#[derive(Clone, Debug, Serialize)]
pub struct Line {
    /// O que foi medido, do primeiro ao último ponto.
    pub stage: String,
    /// Percentis.
    pub summary: Summary,
    /// Limite do percentil 95, se houver.
    pub limit_p95_ms: Option<f64>,
    /// Situação diante do limite.
    pub verdict: Option<Verdict>,
}

impl Report {
    /// Relatório vazio. Mede na hora o custo do próprio coletor.
    pub fn new(profile: &str, seed: u64) -> Self {
        Self {
            profile: profile.into(),
            systems: vec![format!(
                "{} {}",
                std::env::consts::OS,
                std::env::consts::ARCH
            )],
            settings: BTreeMap::new(),
            seed,
            trials: 1,
            warmup_ms: 0,
            discarded: 0,
            collector_ns: collector_cost(),
            lines: Vec::new(),
        }
    }

    /// Registra uma condição do ensaio.
    pub fn with(mut self, name: &str, value: impl fmt::Display) -> Self {
        self.settings.insert(name.into(), value.to_string());
        self
    }

    /// Acrescenta uma medida feita com um só relógio, como tempo virtual ou ida e volta.
    pub fn add(&mut self, stage: &str, samples: &Samples, limit_p95: Option<Duration>) {
        let summary = samples.summary();
        self.lines.push(Line {
            stage: stage.into(),
            summary,
            limit_p95_ms: limit_p95.map(|l| l.as_secs_f64() * 1e3),
            verdict: limit_p95.map(|l| {
                if summary.count > 0 && summary.p95_us <= l.as_secs_f64() * 1e6 {
                    Verdict::Approved
                } else {
                    Verdict::Rejected
                }
            }),
        });
    }

    /// Se toda medida com limite foi aprovada. Inconclusivo não é aprovado.
    pub fn approved(&self) -> bool {
        self.lines
            .iter()
            .all(|l| l.verdict.is_none_or(|v| v == Verdict::Approved))
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "{} em {}", self.profile, self.systems.join(" e "))?;
        for (name, value) in &self.settings {
            writeln!(f, "- {name}: {value}")?;
        }
        writeln!(
            f,
            "- semente {}, {} repetições, {} ms de aquecimento, {} amostras descartadas, coletor {} ns\n",
            self.seed, self.trials, self.warmup_ms, self.discarded, self.collector_ns
        )?;
        writeln!(
            f,
            "| Medida | n | p50 | p95 | p99 | máximo | limite p95 | |"
        )?;
        writeln!(f, "|---|---|---|---|---|---|---|---|")?;
        for line in &self.lines {
            let s = line.summary;
            let ms = |us: f64| format!("{:.2} ms", us / 1e3);
            let limit = line.limit_p95_ms.map_or("—".into(), |l| format!("{l} ms"));
            let verdict = match line.verdict {
                Some(Verdict::Approved) => "aprovado",
                Some(Verdict::Rejected) => "reprovado",
                Some(Verdict::Inconclusive) => "inconclusivo",
                None => "",
            };
            writeln!(
                f,
                "| {} | {} | {} | {} | {} | {} | {limit} | {verdict} |",
                line.stage,
                s.count,
                ms(s.p50_us),
                ms(s.p95_us),
                ms(s.p99_us),
                ms(s.max_us)
            )?;
        }
        Ok(())
    }
}

fn collector_cost() -> u64 {
    const ROUNDS: u32 = 10_000;
    let mut samples = Samples::default();
    let start = Instant::now();
    for _ in 0..ROUNDS {
        samples.add(start.elapsed());
    }
    std::hint::black_box(&samples);
    (start.elapsed() / ROUNDS).as_nanos() as u64
}
