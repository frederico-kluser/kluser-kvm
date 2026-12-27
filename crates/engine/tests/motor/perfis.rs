//! B3 e B6. Entrada sintética, dois motores com WebRTC em loopback e auxiliares
//! simulados em threads. O tempo de CPU inclui as duas pontas e o gerador da carga.
use std::thread::sleep;
use std::time::{Duration, Instant};

use kkvm_engine::Stage;
use kkvm_lab::{Report, Samples};
use rustix::time::{ClockId, clock_gettime};

use super::bancada::{EXIT, Side, controlling, until};

const TRIALS: u32 = 5;
const WARMUP: u32 = 30;
const MEASURE: u32 = 120;
const HZ: u32 = 1_000;
const PERIOD: Duration = Duration::from_millis(1);

fn cpu() -> Duration {
    clock_gettime(ClockId::ProcessCPUTime)
        .try_into()
        .expect("tempo de CPU")
}

fn percent(used: Duration, elapsed: Duration) -> f64 {
    100.0 * used.as_secs_f64() / elapsed.as_secs_f64()
}

fn move_mouse(side: &Side, seconds: u32, samples: &mut Samples) -> usize {
    let start = Instant::now();
    let mut late = 0;
    for i in 0..seconds * HZ {
        let due = start + PERIOD * i;
        sleep(due.saturating_duration_since(Instant::now()));
        let now = Instant::now();
        late += usize::from(now.saturating_duration_since(due) >= PERIOD);
        side.desk.motion(256, 0);
        samples.add(now.elapsed());
    }
    sleep((start + Duration::from_secs(seconds.into())).saturating_duration_since(Instant::now()));
    late
}

fn observe(trials: u32, warmup: u32, measure: u32) {
    let mut report = Report::new("B3 e B6", 0).with("movimentos por segundo", HZ);
    report.trials = trials;
    report.warmup_ms = u64::from(warmup) * 1000;
    let mut motion = Samples::default();
    let mut total_idle = Duration::ZERO;
    let mut total_active = Duration::ZERO;
    let mut idle_time = Duration::ZERO;
    let mut active_time = Duration::ZERO;
    let mut late = 0;
    for attempt in 1..=trials {
        let [a, b] = controlling();
        sleep(Duration::from_secs(warmup.into()));
        let time = Instant::now();
        let before = cpu();
        sleep(Duration::from_secs(measure.into()));
        let idle = cpu() - before;
        let wall = time.elapsed();
        total_idle += idle;
        idle_time += wall;
        assert!(
            a.view()
                .session
                .as_ref()
                .is_some_and(|s| s.stage == Stage::Active)
        );
        let initial = b.desk.cursor();
        let mut discarded = Samples::default();
        move_mouse(&a, warmup, &mut discarded);
        report.discarded += discarded.len() as u64;
        let time = Instant::now();
        let before = cpu();
        late += move_mouse(&a, measure, &mut motion);
        let active = cpu() - before;
        let elapsed = time.elapsed();
        total_active += active;
        active_time += elapsed;
        let expected = (
            initial.0 + i64::from((warmup + measure) * HZ) * 256,
            initial.1,
        );
        until("posição cumulativa", || b.desk.cursor() == expected);
        assert!(a.desk.seen().is_empty());
        a.desk.tap(EXIT);
        assert!(a.wait_end().started && b.wait_end().started);
        assert!(a.desk.pressed().is_empty() && b.desk.pressed().is_empty());
        println!(
            "Repetição {attempt}, repouso {:.3}%, movimento {:.3}%",
            percent(idle, wall),
            percent(active, elapsed)
        );
    }
    assert_eq!(motion.len(), (trials * HZ * measure) as usize);
    report.add(
        "entrada na mesa simulada até o retorno da captura",
        &motion,
        None,
    );
    let times = motion.summary();
    println!("{report}");
    println!(
        "Retorno p50 {:.2} µs, p95 {:.2} µs, p99 {:.2} µs",
        times.p50_us, times.p95_us, times.p99_us
    );
    println!(
        "CPU conjunta em repouso {:.3}%, em movimento {:.3}%, emissões atrasadas ao menos 1 ms {late}",
        percent(total_idle, idle_time),
        percent(total_active, active_time)
    );
}

#[test]
#[ignore = "25 minutos, executar sozinho com --release"]
fn cpu_e_captura_a_mil_hz() {
    observe(TRIALS, WARMUP, MEASURE);
}

#[test]
fn confere_o_medidor_com_duas_mesas() {
    observe(1, 0, 1);
}
