use std::time::Duration;

use crate::Time;

/// Uma amostra por milissegundo é o que manda um mouse rápido, e mais do que qualquer tela mostra.
const FASTEST: Duration = Duration::from_millis(1);
/// Sem fila na rede, nem na rota mais longa uma amostra espera mais do que isto.
const SLOWEST: Duration = Duration::from_millis(4);
/// Com uma fila que não passa, até isto. É a cadência de um mouse comum, e cabe em qualquer rede que leve a imagem.
const RELIEVED: Duration = Duration::from_millis(8);
/// A espera pode ser esta parte da ida e volta, que já demora muito mais.
const PART: u32 = 8;
/// Medidas por decisão. Uma demora só conta se aparece em todas: um pico isolado é da rede sem fio.
const SEEN: u32 = 3;
/// Demora a mais que mostra uma fila.
const QUEUED: Duration = Duration::from_millis(5);
/// A menor ida e volta vale por este tempo, e por mais um tanto igual.
const PERIOD: Duration = Duration::from_secs(30);

/// De quanto em quanto tempo sai uma amostra de movimento.
///
/// Mil amostras por segundo gastam 1,2 Mbit/s, quase tudo em cabeçalhos. Em uma rede estreita elas encheriam a fila
/// em que também estão as teclas, até a sessão cair por falta de notícias. Como cada amostra substitui a anterior,
/// mandar menos não perde nada: o ponteiro só espera um pouco mais.
#[derive(Clone, Debug)]
pub(crate) struct Cadence {
    interval: Duration,
    /// Menor ida e volta do período atual e do anterior. É a da rota, sem fila.
    least: [Duration; 2],
    turned: Time,
    /// Menor das medidas desde a última decisão, e quantas foram.
    recent: Duration,
    seen: u32,
    /// Maior das mesmas medidas. A diferença para a menor revela a variação da rede.
    high: Duration,
    /// Rodadas recentes em que uma resposta curta e outra bem mais longa chegaram juntas.
    varied: [Option<Time>; 5],
}

impl Default for Cadence {
    fn default() -> Self {
        Self {
            interval: FASTEST,
            least: [Duration::MAX; 2],
            turned: Time::ZERO,
            recent: Duration::MAX,
            seen: 0,
            high: Duration::ZERO,
            varied: [None; 5],
        }
    }
}

impl Cadence {
    pub fn interval(&self) -> Duration {
        self.interval
    }

    /// Ida e volta medida agora.
    pub fn measured(&mut self, now: Time, rtt: Duration) {
        if now >= self.turned + PERIOD {
            self.least = [Duration::MAX, self.least[0]];
            self.turned = now;
        }
        self.least[0] = self.least[0].min(rtt);
        self.recent = self.recent.min(rtt);
        self.high = self.high.max(rtt);
        self.seen += 1;
        if self.seen < SEEN {
            return;
        }
        let route = self.least[0].min(self.least[1]);
        let extra = self.recent - route;
        // Na rede sem fio, alguns pulsos podem atrasar juntos. Só contar a
        // variação se vimos o caminho livre no mesmo grupo de amostras.
        if extra <= QUEUED && self.high - self.recent > 2 * QUEUED {
            self.varied.rotate_right(1);
            self.varied[0] = Some(now);
        }
        self.high = Duration::ZERO;
        let short = self.recent <= RELIEVED * 2;
        let jitter = self
            .varied
            .last()
            .copied()
            .flatten()
            .is_some_and(|at| now.saturating_sub(at) < PERIOD / 2);
        self.interval = if extra > QUEUED && !(short && jitter) {
            (self.interval * 2).min(RELIEVED)
        } else {
            // Volta aos poucos, para não encher a fila de novo assim que ela acaba.
            let usual = (route / PART).clamp(FASTEST, SLOWEST);
            (self.interval * 7 / 8).max(usual)
        };
        (self.recent, self.seen) = (Duration::MAX, 0);
    }
}
