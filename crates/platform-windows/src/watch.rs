//! Quando conferir os ganchos, e quando a cobertura já se perdeu.
//!
//! O Windows espera uma resposta do gancho por pouco tempo, 300 ms por padrão. Depois disso entrega
//! o evento aos aplicativos sem avisar, e pode desistir do gancho de vez. A única forma de saber é
//! aplicar um evento inofensivo e ver se ele passa por aqui. Isso conta como atividade da pessoa
//! para o bloqueio automático de tela, então a conferência só acontece quando já houve atividade.

use std::time::Duration;

/// Intervalo entre conferências, em milissegundos.
pub(crate) const BEAT: u32 = 250;

/// Uma resposta que demora mais que isto está perto demais do limite do sistema.
const SLOW: Duration = Duration::from_millis(200);

/// Um evento mais velho que isto, em milissegundos, não esperou aqui: o programa que o aplicou
/// inventou o instante.
const FORGED: u32 = 10_000;

/// Atraso da thread, em milissegundos, que já pode ter deixado eventos escaparem.
const STALL: u32 = 250;

/// Se o sistema pode ter desistido de esperar por um evento que aguardou a thread por `waited`
/// milissegundos e levou `took` para ser respondido.
pub(crate) fn is_late(waited: u32, took: Duration) -> bool {
    let waited = if waited < FORGED { waited } else { 0 };
    Duration::from_millis(waited.into()) + took > SLOW
}

/// O que fazer em uma conferência.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Check {
    /// A thread ficou parada além do que o sistema tolera.
    pub stalled: bool,
    /// Houve atividade que este gancho não explica: teclado e mouse, nesta ordem.
    pub probe: [bool; 2],
}

/// Compara a atividade que o sistema registra com a que os ganchos viram.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Watch {
    beat: u32,
    input: u32,
    calls: [u32; 2],
}

impl Watch {
    /// `now` é o relógio do sistema e `input`, o instante da última entrada, ambos em milissegundos.
    pub fn new(now: u32, input: u32) -> Self {
        Self {
            beat: now,
            input,
            calls: [0; 2],
        }
    }

    /// Chamada a cada [`BEAT`], com quantas vezes cada gancho já foi chamado.
    pub fn check(&mut self, now: u32, input: u32, calls: [u32; 2]) -> Check {
        let stalled = now.wrapping_sub(self.beat) >= BEAT + STALL;
        let active = input != self.input;
        let probe = [0, 1].map(|hook| active && calls[hook] == self.calls[hook]);
        *self = Self {
            beat: now,
            input,
            calls,
        };
        Check { stalled, probe }
    }

    /// A conferência também é entrada para o sistema. Desconta a própria.
    pub fn probed(&mut self, input: u32) {
        self.input = input;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demora_soma_a_espera_e_a_resposta() {
        let ms = Duration::from_millis;
        assert!(!is_late(0, ms(200)) && is_late(0, ms(201)));
        assert!(!is_late(200, ms(0)) && is_late(201, ms(0)));
        assert!(is_late(150, ms(60)));
        // Instante inventado por outro programa, no passado ou no futuro.
        assert!(!is_late(u32::MAX - 5, ms(1)) && !is_late(3_600_000, ms(1)));
    }

    #[test]
    fn sem_atividade_nao_ha_conferencia() {
        let mut watch = Watch::new(1_000, 900);
        for beat in 1..100 {
            let check = watch.check(1_000 + beat * BEAT, 900, [0; 2]);
            assert_eq!(check, Check::default());
        }
    }

    #[test]
    fn atividade_sem_o_gancho_pede_conferencia_so_dele() {
        let mut watch = Watch::new(0, 0);
        assert_eq!(watch.check(250, 240, [3, 0]).probe, [false, true]);
        assert_eq!(watch.check(500, 490, [3, 7]).probe, [true, false]);
        assert_eq!(watch.check(750, 740, [3, 7]).probe, [true, true]);
        assert_eq!(watch.check(1_000, 990, [4, 8]).probe, [false, false]);
    }

    #[test]
    fn a_propria_conferencia_nao_gera_outra() {
        let mut watch = Watch::new(0, 0);
        assert_eq!(watch.check(250, 240, [0, 0]).probe, [true, true]);
        watch.probed(251);
        assert_eq!(watch.check(500, 251, [1, 1]), Check::default());
        assert_eq!(watch.check(750, 251, [1, 1]), Check::default());
    }

    #[test]
    fn thread_parada_e_percebida_mesmo_na_volta_do_relogio() {
        let mut watch = Watch::new(u32::MAX - 100, 0);
        assert!(!watch.check(150, 0, [0; 2]).stalled);
        assert!(!watch.check(649, 0, [0; 2]).stalled, "atraso tolerável");
        assert!(watch.check(1_149, 0, [0; 2]).stalled);
    }
}
