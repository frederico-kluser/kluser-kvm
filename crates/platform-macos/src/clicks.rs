//! Contagem de cliques. No macOS quem aplica o evento diz se ele é simples, duplo ou triplo.

use crate::pointer::Point;
use kkvm_platform::Phase;
use std::time::Duration;

/// Distância, em pontos lógicos, até a qual dois cliques contam como seguidos.
const REACH: f64 = 5.0;

#[derive(Debug)]
pub(crate) struct Clicks {
    interval: Duration,
    last: Option<Click>,
}

#[derive(Clone, Copy, Debug)]
struct Click {
    button: u8,
    at: Point,
    when: Duration,
    count: i64,
}

impl Clicks {
    /// `interval` é o intervalo de clique duplo configurado no sistema.
    pub(crate) fn new(interval: Duration) -> Self {
        Self {
            interval,
            last: None,
        }
    }

    /// Número do clique a que este evento pertence. A subida repete o da descida.
    pub(crate) fn count(&mut self, button: u8, phase: Phase, at: Point, now: Duration) -> i64 {
        let previous = self.last.filter(|c| c.button == button);
        if phase == Phase::Up {
            return previous.map_or(1, |c| c.count);
        }
        let count = previous
            .filter(|c| {
                (c.at.x - at.x).hypot(c.at.y - at.y) <= REACH
                    && now.saturating_sub(c.when) <= self.interval
            })
            .map_or(1, |c| c.count + 1);
        self.last = Some(Click {
            button,
            at,
            when: now,
            count,
        });
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HERE: Point = Point { x: 100.0, y: 100.0 };

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn clicks() -> Clicks {
        Clicks::new(ms(500))
    }

    #[test]
    fn cliques_seguidos_viram_duplo_e_triplo() {
        let mut c = clicks();
        for (start, expected) in [(0, 1), (300, 2), (700, 3), (1_300, 1)] {
            assert_eq!(c.count(1, Phase::Down, HERE, ms(start)), expected);
            assert_eq!(c.count(1, Phase::Up, HERE, ms(start + 50)), expected);
        }
    }

    #[test]
    fn longe_ou_com_outro_botao_comeca_de_novo() {
        let mut c = clicks();
        let far = Point { x: 106.0, y: 100.0 };
        let near = Point { x: 103.0, y: 104.0 };
        assert_eq!(c.count(1, Phase::Down, HERE, ms(0)), 1);
        assert_eq!(c.count(1, Phase::Down, near, ms(100)), 2);
        assert_eq!(c.count(1, Phase::Down, HERE, ms(200)), 3);
        assert_eq!(c.count(1, Phase::Down, far, ms(300)), 1);
        assert_eq!(c.count(2, Phase::Down, far, ms(400)), 1);
        assert_eq!(c.count(1, Phase::Down, far, ms(450)), 1);
    }

    #[test]
    fn soltar_longe_repete_o_numero_da_descida() {
        let mut c = clicks();
        c.count(1, Phase::Down, HERE, ms(0));
        assert_eq!(c.count(1, Phase::Down, HERE, ms(100)), 2);
        let far = Point { x: 300.0, y: 90.0 };
        assert_eq!(c.count(1, Phase::Up, far, ms(5_000)), 2);
        assert_eq!(c.count(3, Phase::Up, far, ms(5_000)), 1);
    }
}
