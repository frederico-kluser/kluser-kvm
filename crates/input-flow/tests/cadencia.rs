//! De quanto em quanto tempo o movimento sai, conforme a rede.

use std::time::Duration;

use kkvm_input_flow::{Outbound, SendPolicy};
use kkvm_wire::PointerMode;

const MS: Duration = Duration::from_millis(1);
const STEP: Duration = Duration::from_micros(125);
/// Eventos do mouse entre dois pulsos, que medem a ida e volta a cada 100 ms.
const PULSE: u32 = 800;

/// Um mouse de 8000 Hz que nunca para.
struct Hand {
    out: Outbound,
    now: Duration,
}

impl Hand {
    fn new() -> Self {
        Self {
            out: Outbound::new(1, PointerMode::Relative, SendPolicy::default()),
            now: Duration::ZERO,
        }
    }

    /// Amostras por segundo neste tempo. A ida e volta é a do pulso de cada número.
    fn rate(&mut self, seconds: u32, rtt: impl Fn(u32) -> Duration) -> u32 {
        let mut sent = 0;
        for event in 0..seconds * 10 * PULSE {
            self.now += STEP;
            if event % PULSE == 0 {
                self.out.pace(self.now, rtt(event / PULSE));
            }
            self.out.move_by(256, 0);
            sent += u32::from(self.out.poll_motion(self.now).is_some());
        }
        sent / seconds
    }
}

#[test]
fn quanto_mais_longe_menos_amostras_ate_um_limite() {
    let rate = |rtt: Duration| {
        let mut hand = Hand::new();
        hand.rate(1, |_| rtt);
        hand.rate(2, |_| rtt)
    };
    let rates = [MS / 2, 8 * MS, 16 * MS, 40 * MS, 300 * MS].map(rate);
    assert_eq!(rates, [1_000, 1_000, 500, 250, 250]);
}

#[test]
fn com_fila_na_rede_o_movimento_cede_e_depois_volta() {
    let mut hand = Hand::new();
    assert!(hand.rate(2, |_| 4 * MS) >= 999);
    hand.rate(1, |_| 60 * MS);
    assert_eq!(hand.rate(2, |_| 60 * MS), 125);
    // Um segundo depois de a fila acabar, ainda com cuidado.
    let soon = hand.rate(1, |_| 4 * MS);
    assert!((125..400).contains(&soon), "{soon}");
    hand.rate(5, |_| 4 * MS);
    assert!(hand.rate(1, |_| 4 * MS) >= 999);
}

/// Na rede sem fio, um pulso demora mais de vez em quando sem que haja fila.
#[test]
fn um_pico_isolado_nao_muda_nada() {
    let mut hand = Hand::new();
    let rate = hand.rate(20, |pulse| if pulse % 3 == 2 { 45 * MS } else { 3 * MS });
    assert!(rate >= 999, "{rate}");
}

/// Uma rota que ficou mais longa parece uma fila, até se ver que é assim mesmo.
#[test]
fn uma_rota_mais_longa_e_aceita_com_o_tempo() {
    let mut hand = Hand::new();
    hand.rate(10, |_| 5 * MS);
    hand.rate(2, |_| 45 * MS);
    assert_eq!(hand.rate(1, |_| 45 * MS), 125);
    hand.rate(60, |_| 45 * MS);
    assert_eq!(hand.rate(1, |_| 45 * MS), 250);
}

/// Cada par de rodadas tem uma com a rota livre e outra com todos os pulsos
/// atrasados. O movimento deve se recuperar mesmo com a variação contínua.
#[test]
fn a_variacao_repetida_em_uma_rota_curta_nao_parece_uma_fila_permanente() {
    let mut hand = Hand::new();
    let varied = |pulse| [4, 20, 14, 12, 13, 14][(pulse % 6) as usize] * MS;
    hand.rate(12, varied);
    assert!(hand.rate(6, varied) >= 990);

    // Uma fila grande não espera a variação sair da memória.
    hand.rate(1, |_| 60 * MS);
    assert_eq!(hand.rate(2, |_| 60 * MS), 125);
}

#[test]
fn uma_fila_curta_mas_constante_continua_a_frear() {
    let mut hand = Hand::new();
    hand.rate(1, |_| 4 * MS);
    hand.rate(1, |_| 12 * MS);
    assert_eq!(hand.rate(2, |_| 12 * MS), 125);
    hand.rate(12, |pulse| if pulse % 3 == 1 { 20 * MS } else { 4 * MS });
    hand.rate(18, |_| 12 * MS);
    assert_eq!(hand.rate(1, |_| 12 * MS), 125);
}
