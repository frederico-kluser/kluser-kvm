//! Leitura dos eixos de um evento cru do XInput2.

/// Como um eixo de posição informa o movimento.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Axis {
    /// O valor é o próprio deslocamento, em pixels.
    Relative,
    /// O valor é uma posição entre `min` e `max`, como em tablets e em máquinas virtuais.
    Absolute { min: f64, max: f64, last: f64 },
}

impl Axis {
    fn moved(&mut self, value: f64, extent: f64) -> f64 {
        match self {
            Axis::Relative => value,
            Axis::Absolute { min, max, last } => {
                let delta = value - std::mem::replace(last, value);
                let range = *max - *min;
                if range > 0.0 {
                    delta * extent / range
                } else {
                    0.0
                }
            }
        }
    }
}

/// Eixo de rolagem.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wheel {
    /// Número do eixo no dispositivo.
    pub number: u16,
    /// Quanto o eixo anda em um entalhe. Pode ser negativo.
    pub increment: f64,
}

/// Eixos conhecidos de um dispositivo: horizontal e vertical.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Axes {
    /// Posição. Por convenção do servidor, são os eixos 0 e 1.
    pub position: [Option<Axis>; 2],
    /// Rolagem.
    pub wheel: [Option<Wheel>; 2],
}

/// Quanto um evento andou.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Moved {
    /// Ponteiro, em pixels.
    pub pointer: [f64; 2],
    /// Roda, em entalhes, positiva para a direita e para cima.
    pub notches: [f64; 2],
}

impl Axes {
    /// Interpreta um evento. `mask` diz quais eixos vieram e `values` traz um valor para cada um.
    pub fn read(
        &mut self,
        mask: &[u32],
        values: impl IntoIterator<Item = f64>,
        screen: [f64; 2],
    ) -> Moved {
        let present = mask.iter().zip(0u16..).flat_map(|(bits, word)| {
            (0..32u16)
                .filter(move |bit| bits >> bit & 1 == 1)
                .map(move |bit| word * 32 + bit)
        });
        let mut moved = Moved::default();
        for (number, value) in present.zip(values) {
            let at = usize::from(number);
            if let Some(Some(axis)) = self.position.get_mut(at) {
                moved.pointer[at] += axis.moved(value, screen[at]);
            }
            for (wheel, notches) in self.wheel.iter().zip(&mut moved.notches) {
                if let Some(wheel) = wheel
                    && wheel.number == number
                    && wheel.increment != 0.0
                {
                    *notches += value / wheel.increment;
                }
            }
        }
        // O servidor conta para baixo; o contrato, para cima.
        moved.notches[1] = -moved.notches[1];
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: [f64; 2] = [1_920.0, 1_080.0];

    fn mouse() -> Axes {
        Axes {
            position: [Some(Axis::Relative); 2],
            wheel: [
                Some(Wheel {
                    number: 2,
                    increment: 120.0,
                }),
                Some(Wheel {
                    number: 3,
                    increment: 120.0,
                }),
            ],
        }
    }

    #[test]
    fn movimento_relativo_vem_so_nos_eixos_marcados() {
        let moved = mouse().read(&[0b11], [3.5, -2.0], SCREEN);
        assert_eq!(moved.pointer, [3.5, -2.0]);
        assert_eq!(moved.notches, [0.0, -0.0]);
        let only_y = mouse().read(&[0b10], [7.0], SCREEN);
        assert_eq!(only_y.pointer, [0.0, 7.0]);
    }

    #[test]
    fn roda_conta_para_cima_e_para_a_direita() {
        let moved = mouse().read(&[0b1100], [60.0, -240.0], SCREEN);
        assert_eq!(moved.notches, [0.5, 2.0]);
        // Alguns drivers usam incremento negativo.
        let mut inverted = mouse();
        inverted.wheel[1] = Some(Wheel {
            number: 3,
            increment: -1.0,
        });
        assert_eq!(inverted.read(&[0b1000], [-1.0], SCREEN).notches[1], -1.0);
    }

    #[test]
    fn posicao_absoluta_vira_deslocamento_em_pixels() {
        let mut tablet = Axes {
            position: [
                Some(Axis::Absolute {
                    min: 0.0,
                    max: 65_535.0,
                    last: 0.0,
                }),
                Some(Axis::Absolute {
                    min: 0.0,
                    max: 0.0,
                    last: 0.0,
                }),
            ],
            wheel: [None; 2],
        };
        let half = tablet.read(&[0b11], [32_767.5, 10.0], SCREEN);
        assert_eq!(half.pointer, [960.0, 0.0], "faixa vazia não move");
        let same = tablet.read(&[0b01], [32_767.5], SCREEN);
        assert_eq!(same.pointer, [0.0, 0.0], "parado não anda");
    }

    #[test]
    fn eixos_altos_e_valores_a_menos_nao_quebram() {
        let mut axes = mouse();
        assert_eq!(axes.read(&[0, 1], [9.0], SCREEN), Moved::default());
        assert_eq!(axes.read(&[0b11], [1.0], SCREEN).pointer, [1.0, 0.0]);
    }
}
