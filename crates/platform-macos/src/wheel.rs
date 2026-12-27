//! Rolagem: das linhas e pontos do macOS para a unidade comum, e de volta.
//!
//! No contrato a rolagem é positiva para cima e para a direita. O macOS usa positivo para cima e
//! para a **esquerda**, então o eixo horizontal troca de sinal nos dois sentidos.

use kkvm_platform::ScrollUnit;

/// Um entalhe de roda, na unidade do protocolo.
const NOTCH: i64 = 120;
/// Linhas aplicadas por entalhe, o costume dos sistemas em que um entalhe é um passo.
const LINES: i64 = 3;
/// Unidades do protocolo por ponto lógico.
const SUBPIXEL: i64 = 256;

/// Um eixo de um evento de rolagem do sistema.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Axis {
    /// Linhas, já com aceleração e com a direção que os aplicativos daqui veriam.
    pub(crate) lines: i64,
    /// Pontos, em eventos contínuos.
    pub(crate) points: f64,
    /// Contagem da roda antes da aceleração. Zero quando o sistema não informa.
    pub(crate) raw: f64,
}

/// Evento de rolagem do sistema.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Wheel {
    /// Trackpad ou roda sem entalhes.
    pub(crate) continuous: bool,
    pub(crate) vertical: Axis,
    pub(crate) horizontal: Axis,
}

impl Axis {
    /// Entalhes girados. A aceleração só aumenta as linhas, então uma contagem crua maior que elas
    /// não é entalhe, e vale um por evento.
    fn notches(self) -> i64 {
        let raw = self.raw.abs();
        let turns = if raw.fract() == 0.0 && raw >= 1.0 && raw <= self.lines.abs() as f64 {
            raw as i64
        } else {
            1
        };
        self.lines.signum() * turns * NOTCH
    }

    fn subpixels(self) -> i64 {
        (self.points * SUBPIXEL as f64).round() as i64
    }
}

impl Wheel {
    /// Rolagem na unidade comum: horizontal, vertical e unidade.
    pub(crate) fn captured(self) -> (i32, i32, ScrollUnit) {
        let (h, v, unit) = if self.continuous {
            (
                self.horizontal.subpixels(),
                self.vertical.subpixels(),
                ScrollUnit::Subpixel,
            )
        } else {
            (
                self.horizontal.notches(),
                self.vertical.notches(),
                ScrollUnit::Notch120,
            )
        };
        let fit = |n: i64| n.clamp(-i64::from(i32::MAX), i64::from(i32::MAX)) as i32;
        (fit(-h), fit(v), unit)
    }
}

/// Rolagem a aplicar, em linhas ou em pontos, com o sinal do macOS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Turn {
    /// `true` para pontos (contínua), falso para linhas.
    pub(crate) points: bool,
    pub(crate) vertical: i32,
    pub(crate) horizontal: i32,
}

/// Guarda o que ainda não completou uma linha ou um ponto.
#[derive(Debug, Default)]
pub(crate) struct Rollover {
    notches: (i64, i64),
    subpixels: (i64, i64),
}

impl Rollover {
    /// Soma a rolagem recebida e devolve o que já dá para aplicar.
    pub(crate) fn apply(&mut self, dx: i32, dy: i32, unit: ScrollUnit) -> Option<Turn> {
        let (rest, step, points) = match unit {
            ScrollUnit::Notch120 => (&mut self.notches, NOTCH / LINES, false),
            ScrollUnit::Subpixel => (&mut self.subpixels, SUBPIXEL, true),
        };
        let take = |rest: &mut i64, delta: i32| {
            *rest += i64::from(delta);
            let whole = *rest / step;
            *rest %= step;
            whole as i32
        };
        let turn = Turn {
            points,
            horizontal: -take(&mut rest.0, dx),
            vertical: take(&mut rest.1, dy),
        };
        (turn.horizontal != 0 || turn.vertical != 0).then_some(turn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notch(lines: i64, raw: f64) -> Wheel {
        Wheel {
            vertical: Axis {
                lines,
                raw,
                points: 10.0 * lines as f64,
            },
            ..Wheel::default()
        }
    }

    #[test]
    fn um_entalhe_vale_120_mesmo_acelerado() {
        assert_eq!(notch(1, 1.0).captured(), (0, 120, ScrollUnit::Notch120));
        // Dois entalhes que a aceleração transformou em sete linhas.
        assert_eq!(notch(-7, 2.0).captured(), (0, -240, ScrollUnit::Notch120));
    }

    #[test]
    fn sem_contagem_crua_confiavel_vale_um_por_evento() {
        for raw in [0.0, 0.1, 10.0, -10.0] {
            assert_eq!(notch(1, raw).captured().1, 120, "{raw}");
        }
        // A direção é a que os aplicativos daqui veriam, inclusive com rolagem natural.
        assert_eq!(notch(-3, 1.0).captured().1, -120);
        assert_eq!(notch(0, 0.0).captured().1, 0);
    }

    #[test]
    fn trackpad_usa_pontos_e_direita_e_positiva() {
        let wheel = Wheel {
            continuous: true,
            vertical: Axis {
                points: 2.5,
                ..Axis::default()
            },
            horizontal: Axis {
                points: -4.0,
                ..Axis::default()
            },
        };
        assert_eq!(wheel.captured(), (1_024, 640, ScrollUnit::Subpixel));
    }

    #[test]
    fn um_entalhe_aplicado_vale_tres_linhas_e_a_fracao_acumula() {
        let mut r = Rollover::default();
        assert_eq!(
            r.apply(0, 120, ScrollUnit::Notch120),
            Some(Turn {
                points: false,
                vertical: 3,
                horizontal: 0
            })
        );
        // Roda de alta resolução: oito avisos de 15 completam o mesmo entalhe.
        let lines: i32 = (0..8)
            .filter_map(|_| r.apply(0, 15, ScrollUnit::Notch120))
            .map(|t| t.vertical)
            .sum();
        assert_eq!(lines, 3);
        assert_eq!(r.apply(0, -39, ScrollUnit::Notch120), None);
        assert_eq!(r.apply(0, -1, ScrollUnit::Notch120).unwrap().vertical, -1);
    }

    #[test]
    fn unidades_nao_se_misturam() {
        let mut r = Rollover::default();
        assert_eq!(r.apply(0, 200, ScrollUnit::Subpixel), None);
        assert_eq!(r.apply(0, 39, ScrollUnit::Notch120), None);
        assert_eq!(
            r.apply(-256, 56, ScrollUnit::Subpixel),
            Some(Turn {
                points: true,
                vertical: 1,
                horizontal: 1
            })
        );
    }

    #[test]
    fn o_que_sai_de_um_mac_chega_igual_em_outro() {
        let wheel = Wheel {
            continuous: true,
            vertical: Axis {
                points: -12.0,
                ..Axis::default()
            },
            horizontal: Axis {
                points: 7.0,
                ..Axis::default()
            },
        };
        let (dx, dy, unit) = wheel.captured();
        assert_eq!(
            Rollover::default().apply(dx, dy, unit),
            Some(Turn {
                points: true,
                vertical: -12,
                horizontal: 7
            })
        );
    }
}
