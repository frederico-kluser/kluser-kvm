//! Q02. O relógio é real. Teclado, mouse e a morte do processo são simulados.
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use kkvm_engine::{Command, Reach, Stage};
use kkvm_platform::{Held, Phase};
use kkvm_session::Cause;
use kkvm_signal::service::RelaySetup;

use super::{Lab, Provider, turn};
use crate::bancada::{A, EXIT, INPUT, SHIFT, Side, begin, controlling, press, release, until};

const MS: Duration = Duration::from_millis(1);

#[derive(Clone, Copy, Debug)]
enum Stop {
    Interface,
    Processo,
    Rede,
    Tecla,
}

fn trials() -> usize {
    std::env::var("KKVM_AMOSTRAS").map_or(100, |n| n.parse::<usize>().unwrap().clamp(1, 1000))
}

fn fail(a: &Side, b: &Side, stop: Stop, station: Option<&turn::Station>) -> Duration {
    // Quando o auxiliar de B trava, é outro processo que precisa soltar esta tecla.
    a.desk.hold(Held::Key(SHIFT), Phase::Down);
    b.wait_seen(&[press(SHIFT)]);
    let start = Instant::now();
    match stop {
        Stop::Interface => a.awake.store(false, Ordering::Relaxed),
        Stop::Processo => {
            b.desk.stall(3_000 * MS);
            a.desk.motion(512, 512);
        }
        Stop::Rede => station.unwrap().freeze(),
        Stop::Tecla => a.desk.tap(EXIT),
    }
    until("limpeza de B", || b.desk.pressed().is_empty());
    let elapsed = start.elapsed();
    b.wait_seen(&[release(SHIFT)]);
    a.desk.hold(Held::Key(SHIFT), Phase::Up);
    let av = a.wait("fim de A", |v| v.session.is_none() && v.outcome.is_some());
    let bv = b.wait("fim de B", |v| v.session.is_none() && v.outcome.is_some());
    let a_end = av.outcome.as_ref().unwrap();
    let b_end = bv.outcome.as_ref().unwrap();
    assert!(a_end.started && b_end.started);
    match stop {
        Stop::Interface => assert_eq!(a_end.cause, Cause::ProcessLost),
        Stop::Processo => {
            // A pode avisar que desistiu antes de o vigia de B derrubar o auxiliar.
            // Sem o evento final do auxiliar, só o substituto poderia ter soltado.
            assert!(matches!(
                b_end.cause,
                Cause::ProcessLost | Cause::PeerStop | Cause::LinkLost
            ));
            assert!(b_end.ending.is_none());
        }
        Stop::Rede => assert!(!a_end.is_expected() && !b_end.is_expected()),
        Stop::Tecla => assert_eq!(a_end.cause, Cause::LocalStop),
    }
    for side in [a, b] {
        until("uso devolvido", || {
            !side.desk.is_watched() && side.desk.pressed().is_empty()
        });
        assert!(side.view().online.is_none());
        side.desk.seen();
        side.desk.tap(A);
        side.wait_seen(&[press(A), release(A)]);
    }
    elapsed
}

fn report(stop: Stop, mut samples: Vec<Duration>) {
    samples.sort();
    let n = samples.len();
    let percentile = |p: usize| samples[(p * n).div_ceil(100) - 1].as_micros();
    let late = samples.iter().filter(|&&d| d > 750 * MS).count();
    println!(
        "{stop:?}, tentativas {n}, limpezas acima de 750 ms {late}, p50 {} µs, p95 {} µs, p99 {} µs",
        percentile(50),
        percentile(95),
        percentile(99)
    );
}

fn local(stop: Stop) {
    let mut samples = Vec::new();
    for _ in 0..trials() {
        let [a, b] = controlling();
        samples.push(fail(&a, &b, stop, None));
    }
    report(stop, samples);
}

#[test]
#[ignore = "cem falhas com o relógio real"]
fn painel_congelado() {
    local(Stop::Interface);
}

#[test]
#[ignore = "cem falhas com o relógio real"]
fn processo_congelado() {
    local(Stop::Processo);
}

#[test]
#[ignore = "cem encerramentos com o relógio real"]
fn tecla_de_saida() {
    local(Stop::Tecla);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "cem cortes de rede com o relógio real"]
async fn corte_do_relay() {
    let mut samples = Vec::new();
    for _ in 0..trials() {
        let station = turn::Station::udp().await;
        let lab = Lab::with_relay(Some(RelaySetup {
            provider: Arc::new(Provider(station.url())),
            per_month: 8,
            per_day: 4,
        }))
        .await;
        lab.invite(Reach::RelayOnly, false);
        lab.b.ask(Command::Decide(Some(INPUT)));
        lab.a.wait_stage(Stage::Ready);
        lab.b.wait_stage(Stage::Ready);
        begin(&lab.a, &lab.b);
        samples.push(fail(&lab.a, &lab.b, Stop::Rede, Some(&station)));
    }
    report(Stop::Rede, samples);
}
