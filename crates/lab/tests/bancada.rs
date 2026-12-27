//! F04: a bancada mede certo antes de medir qualquer coisa.

use std::collections::HashSet;
use std::time::Duration;

use kkvm_lab::{
    Action, Calibration, Conditions, Exchange, Load, Net, Profile, Report, Rng, Samples, Verdict,
};
use kkvm_wire::Phase;

const MS: Duration = Duration::from_millis(1);

#[test]
fn percentis_de_uma_sequencia_conhecida() {
    let mut samples = Samples::default();
    for i in (1..=1000).rev() {
        samples.add(MS * i);
    }
    let s = samples.summary();
    assert_eq!((s.count, s.p50_us), (1000, 500_000.0));
    assert_eq!(
        (s.p95_us, s.p99_us, s.max_us),
        (950_000.0, 990_000.0, 1_000_000.0)
    );
    assert_eq!(samples.above(MS * 990), 10);
    assert_eq!(Samples::default().summary().max_us, 0.0);
}

#[test]
fn rede_atrasa_perde_e_reordena_como_pedido() {
    let run = |seed| {
        let mut net = Net::new(
            seed,
            Conditions {
                delay: MS * 10,
                jitter: MS * 5,
                loss: 0.1,
                duplicate: 0.05,
                ..Conditions::default()
            },
        );
        for i in 0..20_000u64 {
            net.send(MS * i as u32, 100, i);
        }
        let mut seen = Vec::new();
        while let Some(at) = net.next_arrival() {
            let i = net.receive(at).expect("chegou");
            let took = at - MS * i as u32;
            assert!((MS * 10..=MS * 15).contains(&took), "{took:?}");
            seen.push(i);
        }
        (seen, net.lost)
    };
    let (seen, lost) = run(7);
    assert!((1_800..2_200).contains(&lost), "{lost}");
    let unique: HashSet<_> = seen.iter().collect();
    assert_eq!(unique.len() as u64 + lost, 20_000);
    assert!(seen.len() > unique.len(), "duplicou");
    assert!(seen.windows(2).any(|w| w[0] > w[1]), "reordenou");
    assert_eq!(run(7), (seen, lost), "a semente reproduz");
    assert_ne!(run(8).1, lost);
}

#[test]
fn gargalo_enfileira_e_depois_descarta() {
    // 1 Mbit/s: um pacote de 972 bytes ocupa 8 ms.
    let mut net = Net::new(
        1,
        Conditions {
            delay: Duration::ZERO,
            bandwidth: Some(1_000_000),
            queue: MS * 40,
            ..Conditions::default()
        },
    );
    for i in 0..20u32 {
        net.send(Duration::ZERO, 972, i);
    }
    assert_eq!(net.next_arrival(), Some(MS * 8));
    let mut last = Duration::ZERO;
    while let Some(at) = net.next_arrival() {
        net.receive(at);
        last = at;
    }
    assert_eq!((last, net.lost), (MS * 48, 14));
}

/// Dois relógios com origem diferente e 40 ppm de diferença de ritmo.
#[test]
fn calibracao_encontra_o_desvio_e_declara_o_erro() {
    let ahead = Duration::from_secs(1000);
    let remote = |real: Duration| ahead + real + real.mul_f64(40e-6);
    let mut rng = Rng::new(3);
    let mut exchanges = |start: Duration| {
        (0..50)
            .map(|i| {
                let sent = start + MS * 20 * i;
                let there = sent + MS + Duration::from_micros(rng.below(3_000));
                let back = there + MS / 10;
                let received = back + MS + Duration::from_micros(rng.below(3_000));
                Exchange {
                    sent,
                    remote_received: remote(there),
                    remote_sent: remote(back),
                    received,
                }
            })
            .collect::<Vec<_>>()
    };
    let before = exchanges(Duration::ZERO);
    let after = exchanges(Duration::from_secs(60));
    let calibration = Calibration::between(&before, &after).expect("trocas dos dois lados");
    let truth = MS * 5;
    let sent = Duration::from_secs(30);
    let measured = calibration
        .one_way(sent, remote(sent + truth))
        .expect("coerente");
    let error = measured.abs_diff(truth);
    assert!(
        error <= calibration.uncertainty(),
        "{error:?} > {:?}",
        calibration.uncertainty()
    );
    assert!(calibration.uncertainty() < MS * 3);
    assert!(Calibration::between(&before, &[]).is_none());
}

#[test]
fn medida_unilateral_sem_calibracao_nunca_aprova() {
    let mut samples = Samples::default();
    samples.add(MS);
    let summary = samples.summary();
    assert_eq!(
        Calibration::judge_p95(None, &summary, MS * 100),
        Verdict::Inconclusive
    );

    let e = Exchange {
        sent: Duration::ZERO,
        remote_received: MS,
        remote_sent: MS,
        received: MS * 2,
    };
    let c = Calibration::between(&[e], &[e]).expect("calibra");
    assert_eq!(c.uncertainty(), MS);
    for (limit, verdict) in [
        (MS * 2, Verdict::Approved),
        (MS * 3 / 2, Verdict::Inconclusive),
    ] {
        assert_eq!(Calibration::judge_p95(Some(&c), &summary, limit), verdict);
    }
    let mut slow = Samples::default();
    slow.add(MS * 10);
    assert_eq!(
        Calibration::judge_p95(Some(&c), &slow.summary(), MS * 5),
        Verdict::Rejected
    );
}

#[test]
fn carga_e_reprodutivel_e_solta_tudo_o_que_pressiona() {
    for profile in [Profile::Typing, Profile::Mouse(1000), Profile::Mixed] {
        let actions = |seed| {
            let mut load = Load::new(profile, seed);
            let mut list: Vec<_> = load.by_ref().take(5_000).collect();
            list.extend(load.finish());
            list
        };
        let list = actions(5);
        assert_eq!(list, actions(5));
        assert!(list.windows(2).all(|w| w[0].0 <= w[1].0), "em ordem");
        let mut held = HashSet::new();
        for (_, action) in &list {
            match *action {
                Action::Key(usage, Phase::Down) => assert!(held.insert((usage.usage, 0))),
                Action::Key(usage, Phase::Up) => assert!(held.remove(&(usage.usage, 0))),
                Action::Button(b, Phase::Down) => assert!(held.insert((b.into(), 1))),
                Action::Button(b, Phase::Up) => assert!(held.remove(&(b.into(), 1))),
                _ => {}
            }
        }
        assert!(held.is_empty(), "{profile:?}");
    }
    let last = Load::new(Profile::Mouse(1000), 1).take(1001).last();
    assert_eq!(last.map(|(at, _)| at), Some(Duration::from_secs(1)));
}

#[test]
fn relatorio_traz_o_que_e_preciso_para_repetir() {
    let mut samples = Samples::default();
    for i in 1..=100 {
        samples.add(MS * i);
    }
    let mut report = Report::new("B1", 42).with("perda", "1%");
    report.discarded = 7;
    report.add("evento → API", &samples, Some(MS * 95));
    report.add("sem limite", &samples, None);
    assert!(report.approved());
    let json = serde_json::to_value(&report).expect("serializa");
    assert_eq!(json["seed"], 42);
    assert_eq!(json["discarded"], 7);
    assert_eq!(json["settings"]["perda"], "1%");
    assert_eq!(json["lines"][0]["verdict"], "approved");
    assert_eq!(json["lines"][0]["summary"]["p95_us"], 95_000.0);
    assert!(json["collector_ns"].is_u64());
    assert!(
        report
            .to_string()
            .contains("| evento → API | 100 | 50.00 ms | 95.00 ms |")
    );

    report.add("apertado", &samples, Some(MS * 94));
    assert!(!report.approved());
    let mut empty = Report::new("B1", 1);
    empty.add("nada medido", &Samples::default(), Some(MS));
    assert!(!empty.approved(), "sem amostras não há aprovação");
}
