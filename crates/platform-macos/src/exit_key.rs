//! A tecla de saída chega por dois caminhos: o tap e um atalho global do sistema.
//!
//! O atalho dispara quando o tap deixa a tecla passar, e continua disparando quando o tap morreu,
//! está cego ou há entrada segura. Aqui os dois viram uma sequência só.

use kkvm_platform::Phase;
use std::time::Duration;

#[derive(Debug, Default)]
pub(crate) struct ExitPaths {
    seen: Option<Duration>,
    pending: bool,
}

impl ExitPaths {
    /// O atalho chega poucos milissegundos depois do tap. A folga é para uma máquina carregada; se
    /// ela estourar, sobra uma saída repetida, nunca uma saída perdida.
    const WINDOW: Duration = Duration::from_millis(500);

    /// O tap viu a descida.
    pub(crate) fn tap_saw(&mut self, now: Duration) {
        self.seen = Some(now);
    }

    /// O atalho disparou. `true` quando ele traz algo que o tap não viu.
    pub(crate) fn hotkey(&mut self, phase: Phase, now: Duration) -> bool {
        match phase {
            Phase::Down => {
                let fresh = |t: Duration| now.saturating_sub(t) <= Self::WINDOW;
                self.pending = !self.seen.is_some_and(fresh);
                self.pending
            }
            Phase::Up => std::mem::take(&mut self.pending),
        }
    }

    /// `true`, uma vez, se uma descida entregue pelo atalho ficou sem a subida.
    pub(crate) fn take_pending(&mut self) -> bool {
        std::mem::take(&mut self.pending)
    }
}

/// Máscaras de modificador do Carbon.
const CARBON: [u32; 4] = [
    1 << 8,  // Command
    1 << 9,  // Shift
    1 << 11, // Option
    1 << 12, // Control
];

/// Combinações a registrar. Um atalho sem modificador não dispara com Shift pressionado, e sair tem
/// de funcionar com qualquer coisa segurada.
pub(crate) fn combinations() -> [u32; 16] {
    std::array::from_fn(|n| {
        CARBON
            .iter()
            .enumerate()
            .filter(|(i, _)| n & (1 << i) != 0)
            .fold(0, |mask, (_, bit)| mask | bit)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn o_mesmo_toque_visto_pelos_dois_caminhos_conta_uma_vez() {
        let mut exit = ExitPaths::default();
        exit.tap_saw(ms(1_000));
        assert!(!exit.hotkey(Phase::Down, ms(1_006)));
        assert!(!exit.hotkey(Phase::Up, ms(1_080)));
        // Tecla mantida: cada repetição passa pelo tap antes.
        exit.tap_saw(ms(1_900));
        assert!(!exit.hotkey(Phase::Down, ms(1_902)));
        assert!(!exit.take_pending());
    }

    #[test]
    fn com_o_tap_cego_o_atalho_entrega_descida_e_subida() {
        let mut exit = ExitPaths::default();
        for start in [ms(0), ms(5_000)] {
            assert!(exit.hotkey(Phase::Down, start));
            assert!(exit.hotkey(Phase::Up, start + ms(80)));
            assert!(!exit.hotkey(Phase::Up, start + ms(90)), "uma subida só");
        }
        // O tap viu um toque antigo e morreu depois.
        exit.tap_saw(ms(6_000));
        assert!(exit.hotkey(Phase::Down, ms(9_000)));
    }

    #[test]
    fn uma_subida_perdida_nao_bloqueia_a_proxima_saida() {
        let mut exit = ExitPaths::default();
        assert!(exit.hotkey(Phase::Down, ms(0)));
        assert!(exit.hotkey(Phase::Down, ms(2_000)));
        assert!(exit.take_pending());
        assert!(!exit.take_pending());
        assert!(!exit.hotkey(Phase::Up, ms(2_100)));
    }

    #[test]
    fn sair_funciona_com_qualquer_modificador() {
        let all = combinations();
        assert_eq!(all[0], 0);
        assert_eq!(all[15], 0x1B00);
        let mut unique = all.to_vec();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), 16);
    }
}
