//! P05: posição de cliques e arrastes sob perda, repetição e reordenação.

use std::collections::VecDeque;
use std::time::Duration;

use kkvm_input_flow::*;
use kkvm_wire::*;
use proptest::prelude::*;

const GEN: u32 = 7;

fn ms(v: u64) -> Time {
    Duration::from_millis(v)
}

fn us(v: u64) -> Time {
    Duration::from_micros(v)
}

fn motion(seq: u32, edge: u32, px: i64) -> Packet {
    let body = Body::MotionRelative {
        edge,
        total_x: px * SUBPIXEL,
        total_y: 0,
    };
    Packet {
        generation: GEN,
        seq,
        body,
    }
}

fn click(seq: u32, motion_seq: u32, px: i64, phase: Phase) -> Packet {
    let anchor = Anchor::Relative {
        motion_seq,
        total_x: px * SUBPIXEL,
        total_y: 0,
    };
    Packet {
        generation: GEN,
        seq,
        body: Body::Button {
            anchor,
            button: 1,
            phase,
        },
    }
}

/// Ponteiro de teste que registra onde cada transição caiu.
#[derive(Default)]
struct Pointer {
    x: i64,
    y: i64,
    path: Vec<i64>,
    edges: Vec<(Step, i64, i64)>,
}

impl Pointer {
    fn apply(&mut self, step: Step) {
        match step {
            Step::MoveBy { dx, dy } => {
                self.x += dx;
                self.y += dy;
                self.path.push(self.x);
            }
            Step::MoveTo { .. } => {}
            other => self.edges.push((other, self.x, self.y)),
        }
    }
}

fn permutations<T: Clone>(items: &[T]) -> Vec<Vec<T>> {
    if items.len() <= 1 {
        return vec![items.to_vec()];
    }
    (0..items.len())
        .flat_map(|i| {
            let mut rest = items.to_vec();
            let head = rest.remove(i);
            permutations(&rest).into_iter().map(move |mut p| {
                p.insert(0, head.clone());
                p
            })
        })
        .collect()
}

/// O exemplo do contrato: o movimento 51 termina em 420, a transição 9 acontece ali e o movimento
/// 52, em 470, já pertence à transição 9.
#[test]
fn exemplo_do_contrato_em_todas_as_ordens_de_chegada() {
    for phase in [Phase::Down, Phase::Up] {
        let all = [
            motion(51, 8, 420),
            click(9, 51, 420, phase),
            motion(52, 9, 470),
        ];
        for drop_first in [false, true] {
            let packets = if drop_first { &all[1..] } else { &all[..] };
            for order in permutations(packets) {
                let mut inbound =
                    Inbound::new(GEN, PointerMode::Relative, InboundLimits::default());
                let mut pointer = Pointer::default();
                for seq in 1..=8 {
                    inbound
                        .input(&click(seq, 50, 400, Phase::Up), &mut |s| pointer.apply(s))
                        .unwrap();
                }
                pointer.edges.clear();
                pointer.path.clear();
                for packet in &order {
                    let sink = &mut |s| pointer.apply(s);
                    match packet.body.lane() {
                        Lane::Input => inbound.input(packet, sink).unwrap(),
                        _ => inbound.motion(ms(1), packet, sink).unwrap(),
                    }
                }
                assert_eq!(pointer.edges.len(), 1);
                assert_eq!(
                    pointer.edges[0].1,
                    420 * SUBPIXEL,
                    "clique fora da âncora: {order:?}"
                );
                assert_eq!(pointer.x, 470 * SUBPIXEL, "posição final: {order:?}");
                assert!(
                    pointer.path.is_sorted(),
                    "o ponteiro não pode ir e voltar: {order:?}"
                );
                assert!(inbound.check(ms(10_000)).is_ok(), "nada pode ficar retido");
            }
        }
    }
}

#[test]
fn ultimo_movimento_perdido_e_repetido_ate_confirmar() {
    let mut out = Outbound::new(GEN, PointerMode::Relative, SendPolicy::default());
    let mut inbound = Inbound::new(GEN, PointerMode::Relative, InboundLimits::default());
    let mut pointer = Pointer::default();
    out.move_by(300, -40);
    let lost = out.poll_motion(ms(0)).unwrap();
    assert!(
        out.poll_motion(ms(5)).is_none(),
        "ainda não é hora de repetir"
    );
    let again = out.poll_motion(ms(15)).unwrap();
    assert_eq!(again, lost, "repete o mesmo estado cumulativo");
    let third = out.poll_motion(ms(45)).unwrap();
    for packet in [again, third] {
        inbound
            .motion(ms(46), &packet, &mut |s| pointer.apply(s))
            .unwrap();
    }
    assert_eq!(
        (pointer.x, pointer.y),
        (300, -40),
        "repetição não soma duas vezes"
    );
    out.confirm_motion(inbound.motion_applied());
    assert!(
        out.poll_motion(ms(10_000)).is_none(),
        "confirmado, para de repetir"
    );
    assert_eq!(out.next_motion_at(), None);
}

#[test]
fn repeticao_recua_ate_o_teto() {
    let mut out = Outbound::new(GEN, PointerMode::Relative, SendPolicy::default());
    out.move_by(1, 0);
    let sent = (0..1_000)
        .filter(|t| out.poll_motion(ms(*t)).is_some())
        .count();
    assert!(
        (10..=14).contains(&sent),
        "sem confirmação por 1 s foram {sent} envios"
    );
}

#[test]
fn transicao_que_nao_chega_encerra_no_prazo() {
    let mut inbound = Inbound::new(GEN, PointerMode::Relative, InboundLimits::default());
    inbound
        .motion(ms(100), &motion(1, 1, 10), &mut |_| {
            panic!("não pode aplicar")
        })
        .unwrap();
    // Amostras seguintes da mesma transição não renovam o prazo.
    inbound
        .motion(ms(300), &motion(2, 1, 20), &mut |_| {
            panic!("não pode aplicar")
        })
        .unwrap();
    assert!(inbound.check(ms(349)).is_ok());
    assert_eq!(inbound.check(ms(350)), Err(FlowError::MissingEdge));
}

#[test]
fn fluxo_continuo_adiantado_nao_estoura_o_prazo() {
    // O movimento chega sempre uma transição à frente, mas cada uma chega 40 ms depois.
    let mut inbound = Inbound::new(GEN, PointerMode::Relative, InboundLimits::default());
    for i in 1..200u32 {
        let now = ms(u64::from(i) * 40);
        inbound
            .motion(now, &motion(i * 2, i + 1, i64::from(i)), &mut |_| {})
            .unwrap();
        inbound
            .input(
                &click(i, i * 2 - 1, i64::from(i) - 1, Phase::Up),
                &mut |_| {},
            )
            .unwrap();
        inbound.check(now).unwrap();
    }
}

#[test]
fn retencao_de_futuros_e_limitada() {
    let mut inbound = Inbound::new(GEN, PointerMode::Relative, InboundLimits::default());
    for i in 0..10_000u32 {
        inbound
            .motion(ms(0), &motion(i + 1, i + 1, 1), &mut |_| {
                panic!("não pode aplicar")
            })
            .unwrap();
    }
    assert!(
        std::mem::size_of::<Inbound>() < 1_024,
        "a retenção vive em tamanho fixo"
    );
}

#[test]
fn lacuna_repeticao_e_outra_geracao_encerram() {
    let sink = &mut |_| {};
    let new = || Inbound::new(GEN, PointerMode::Relative, InboundLimits::default());
    assert_eq!(
        new().input(&click(2, 0, 0, Phase::Down), sink),
        Err(FlowError::Sequence)
    );
    let mut repeated = new();
    repeated.input(&click(1, 0, 0, Phase::Down), sink).unwrap();
    assert_eq!(
        repeated.input(&click(1, 0, 0, Phase::Down), sink),
        Err(FlowError::Sequence)
    );
    let old = Packet {
        generation: GEN - 1,
        ..click(1, 0, 0, Phase::Down)
    };
    assert_eq!(new().input(&old, sink), Err(FlowError::Generation));
    assert_eq!(
        new().input(&motion(1, 0, 1), sink),
        Err(FlowError::Mode),
        "via errada"
    );
    let mut absolute = Inbound::new(GEN, PointerMode::Absolute, InboundLimits::default());
    assert_eq!(
        absolute.input(&click(1, 0, 0, Phase::Down), sink),
        Err(FlowError::Mode)
    );
}

#[test]
fn geometria_antiga_nao_recebe_clique() {
    let mut out = Outbound::new(GEN, PointerMode::Absolute, SendPolicy::default());
    let mut inbound = Inbound::new(GEN, PointerMode::Absolute, InboundLimits::default());
    inbound.set_geometry(2);
    out.move_to(1, 0, 500, 500);
    let mut steps = Vec::new();
    let down = out.edge(Edge::Button {
        button: 1,
        phase: Phase::Down,
    });
    inbound.input(&down, &mut |s| steps.push(s)).unwrap();
    assert_eq!(
        steps,
        [Step::Button {
            button: 1,
            phase: Phase::Down,
            on_target: false
        }]
    );
    steps.clear();
    out.move_to(2, 1, 900, 100);
    let down = out.edge(Edge::Button {
        button: 1,
        phase: Phase::Down,
    });
    inbound.input(&down, &mut |s| steps.push(s)).unwrap();
    assert_eq!(
        steps,
        [
            Step::MoveTo {
                monitor: 1,
                x: 900,
                y: 100
            },
            Step::Button {
                button: 1,
                phase: Phase::Down,
                on_target: true
            }
        ]
    );
}

/// Entrada de 8.000 Hz agregada a três cadências. O erro é medido no instante de cada evento.
#[test]
fn cadencias_de_envio_limitam_pacotes_sem_erro_final() {
    let mut rows = Vec::new();
    for rate in [125u32, 500, 1_000] {
        let mut out = Outbound::new(GEN, PointerMode::Relative, SendPolicy::at_rate(rate));
        let mut inbound = Inbound::new(GEN, PointerMode::Relative, InboundLimits::default());
        let mut pointer = Pointer::default();
        let (mut sent, mut truth, mut worst) = (0u32, 0i64, 0i64);
        for i in 0..16_000u64 {
            let now = us(i * 125);
            // 4.000 pixels por segundo, um movimento rápido de verdade.
            out.move_by(128, 0);
            truth += 128;
            while let Some(p) = out.poll_motion(now) {
                sent += 1;
                inbound.motion(now, &p, &mut |s| pointer.apply(s)).unwrap();
                out.confirm_motion(inbound.motion_applied());
            }
            worst = worst.max(truth - pointer.x);
        }
        let last = out.poll_motion(ms(5_000)).map(|p| {
            inbound
                .motion(ms(5_000), &p, &mut |s| pointer.apply(s))
                .unwrap();
        });
        let _ = last;
        assert_eq!(pointer.x, truth, "sem drift quando o mouse para");
        assert!(sent <= rate * 2 + 1, "{rate}/s enviou {sent} em 2 s");
        rows.push((rate, sent / 2, worst as f64 / SUBPIXEL as f64));
    }
    for pair in rows.windows(2) {
        assert!(
            pair[0].2 > pair[1].2,
            "mais envios, menos defasagem: {rows:?}"
        );
    }
    println!("envios/s pedidos, medidos, defasagem espacial máxima em px: {rows:?}");
}

#[derive(Clone, Debug)]
enum Op {
    Move(i16, i16),
    Edge(bool),
    Wait(u8),
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        5 => (any::<i16>(), any::<i16>()).prop_map(|(x, y)| Op::Move(x, y)),
        2 => any::<bool>().prop_map(Op::Edge),
        3 => (1u8..12).prop_map(Op::Wait),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 1_500, ..ProptestConfig::default() })]

    /// Rede hostil: a via de movimento perde, duplica e embaralha; a confiável só atrasa. Toda
    /// transição cai na âncora exata, na ordem, uma única vez, e a posição final coincide.
    #[test]
    fn transicoes_caem_na_ancora_e_posicao_final_coincide(
        ops in prop::collection::vec(op(), 1..150),
        noise in prop::collection::vec(any::<u8>(), 64),
    ) {
        let mut out = Outbound::new(GEN, PointerMode::Relative, SendPolicy::at_rate(500));
        let mut inbound = Inbound::new(GEN, PointerMode::Relative, InboundLimits::default());
        let mut pointer = Pointer::default();
        let mut truth = (0i64, 0i64);
        let mut expected = Vec::new();
        let mut reliable: VecDeque<(u64, Packet)> = VecDeque::new();
        let mut loose: Vec<(u64, Packet)> = Vec::new();
        let mut now = 0u64;
        let mut tick = 0usize;
        let mut roll = |n: u8| { tick += 1; noise[tick % noise.len()].wrapping_add(tick as u8) % n };

        let mut deliver = |now: u64, reliable: &mut VecDeque<(u64, Packet)>, loose: &mut Vec<(u64, Packet)>, out: &mut Outbound, pointer: &mut Pointer| {
            loose.retain(|(at, p)| {
                if *at <= now { inbound.motion(ms(now), p, &mut |s| pointer.apply(s)).unwrap(); }
                *at > now
            });
            while reliable.front().is_some_and(|(at, _)| *at <= now) {
                let (_, p) = reliable.pop_front().unwrap();
                inbound.input(&p, &mut |s| pointer.apply(s)).unwrap();
            }
            inbound.check(ms(now)).unwrap();
            out.confirm_motion(inbound.motion_applied());
        };

        let quiet = (0..60).map(|_| Op::Wait(10));
        let total = ops.len();
        for (i, op) in ops.into_iter().chain(quiet).enumerate() {
            match op {
                Op::Move(x, y) => {
                    truth.0 += i64::from(x);
                    truth.1 += i64::from(y);
                    out.move_by(i64::from(x), i64::from(y));
                }
                Op::Edge(down) => {
                    let phase = if down { Phase::Down } else { Phase::Up };
                    expected.push((phase, truth.0, truth.1));
                    let p = out.edge(Edge::Button { button: 1, phase });
                    let last = reliable.back().map_or(0, |(at, _)| *at);
                    reliable.push_back(((now + u64::from(roll(60))).max(last), p));
                }
                Op::Wait(d) => now += u64::from(d),
            }
            if let Some(p) = out.poll_motion(ms(now)) {
                // Na fase final a rede volta a funcionar.
                if i >= total || roll(100) >= 30 {
                    loose.push((now + u64::from(roll(40)), p));
                    if roll(100) < 10 { loose.push((now + u64::from(roll(80)), p)); }
                }
            }
            deliver(now, &mut reliable, &mut loose, &mut out, &mut pointer);
        }
        let got: Vec<_> = pointer.edges.iter().map(|(s, x, y)| {
            let Step::Button { phase, on_target: true, .. } = s else { panic!("{s:?}") };
            (*phase, *x, *y)
        }).collect();
        prop_assert_eq!(got, expected);
        prop_assert_eq!((pointer.x, pointer.y), truth);
        prop_assert_eq!(out.next_motion_at(), None, "tudo confirmado");
    }
}
