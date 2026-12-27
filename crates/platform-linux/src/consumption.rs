//! Quando a resposta do [`Tap`](kkvm_platform::Tap) devolve a entrada.

use kkvm_platform::Verdict;

/// Nem o X11 nem os compositores sabem devolver um evento só: a entrada fica retida inteira ou não
/// fica.
///
/// Enquanto nada foi consumido, uma recusa só diz que o controle ainda não começou, porque o outro
/// computador não respondeu, e a entrada continua retida. Depois, ela diz que o controle acabou.
#[derive(Clone, Copy, Debug, Default)]
pub struct Consumption {
    began: bool,
}

impl Consumption {
    /// Anota a resposta a um evento. Verdadeiro quando ela manda devolver a entrada.
    pub fn over(&mut self, verdict: Verdict) -> bool {
        self.began |= verdict == Verdict::Swallow;
        self.began && verdict == Verdict::Pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recusa_so_encerra_depois_que_algo_foi_consumido() {
        let mut consumption = Consumption::default();
        assert!(!consumption.over(Verdict::Pass), "ainda não começou");
        assert!(!consumption.over(Verdict::Pass));
        assert!(!consumption.over(Verdict::Swallow));
        assert!(!consumption.over(Verdict::Swallow));
        assert!(consumption.over(Verdict::Pass));
    }
}
