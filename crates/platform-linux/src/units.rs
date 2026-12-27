//! Contas de fração: nenhum deslocamento pequeno se perde no arredondamento.

/// Junta quantidades inteiras e entrega só passos completos.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Steps(i64);

impl Steps {
    /// Soma `amount`, contado em partes de `per_step`, e devolve os passos completos.
    pub fn take(&mut self, amount: i64, per_step: i64) -> i64 {
        let total = self.0.saturating_add(amount);
        self.0 = total % per_step;
        total / per_step
    }
}

/// O mesmo para valores com casas decimais.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fraction(f64);

impl Fraction {
    /// Soma `amount` e devolve a parte inteira acumulada.
    pub fn take(&mut self, amount: f64) -> i32 {
        let total = self.0 + amount;
        if !total.is_finite() {
            return 0;
        }
        self.0 = total.fract();
        total as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passos_guardam_o_resto_nos_dois_sentidos() {
        let mut steps = Steps::default();
        let forward: i64 = (0..1_000).map(|_| steps.take(100, 256)).sum();
        assert_eq!(forward, 100_000 / 256);
        let back: i64 = (0..1_000).map(|_| steps.take(-100, 256)).sum();
        assert_eq!(forward + back, 0, "ir e voltar termina no mesmo lugar");
        assert_eq!(steps, Steps::default());
        assert_eq!(steps.take(i64::MAX, 256), i64::MAX / 256);
        assert!(
            steps.take(i64::MAX, 256) > 0,
            "satura em vez de dar a volta"
        );
    }

    #[test]
    fn fracao_acumula_e_ignora_valor_invalido() {
        let mut fraction = Fraction::default();
        assert_eq!((0..10).map(|_| fraction.take(0.25)).sum::<i32>(), 2);
        assert_eq!(fraction.take(f64::NAN), 0);
        assert_eq!(fraction.take(f64::INFINITY), 0);
        assert_eq!(fraction.take(0.5), 1, "o resto anterior continua valendo");
        assert_eq!(fraction.take(-1.75), -1);
        assert_eq!(fraction.take(-0.25), -1);
        assert_eq!(fraction.take(1e300), i32::MAX);
    }
}
