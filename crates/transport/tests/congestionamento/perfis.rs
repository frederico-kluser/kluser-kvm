//! Q01 e Q04. A medição termina na aplicação pelo fluxo de entrada ou na chegada de
//! um quadro completo. Não inclui o sistema de janelas ou o tempo de um monitor físico.

use super::{CABLE, Case, FULL, MS, Rig, SECOND, Samples, Screen, name};
use kkvm_lab::Report;
use std::time::Duration;

const TRIALS: u32 = 5;
const WARMUP: u32 = 30;
const MEASURE: u32 = 120;
const SEED: u64 = 4_202;

struct Profile {
    label: &'static str,
    mbps: u64,
    shared: bool,
    delay: Duration,
    jitter: Duration,
    loss: f64,
    video: bool,
}

const LAN: Profile = Profile {
    label: "B1",
    mbps: 1000,
    shared: false,
    delay: Duration::from_micros(500),
    jitter: Duration::ZERO,
    loss: 0.0,
    video: false,
};

impl Profile {
    fn measure(&self) -> Report {
        let mut report = Report::new(self.label, SEED)
            .with("vazão (Mbit/s)", self.mbps)
            .with("atraso por sentido (µs)", self.delay.as_micros())
            .with("variação (ms)", self.jitter.as_millis())
            .with("perda (%)", 100.0 * self.loss)
            .with("imagem", self.video)
            .with("meio compartilhado", self.shared);
        report.trials = TRIALS;
        report.warmup_ms = u64::from(WARMUP) * 1_000;
        let mut motion = Samples::default();
        let mut keys = Samples::default();
        let mut rtt = Samples::default();
        let mut frames = Samples::default();
        let mut losses = 0;
        let mut skipped = 0;
        for trial in 0..TRIALS {
            let case = Case {
                seed: SEED + u64::from(trial),
                delay: self.delay,
                jitter: self.jitter,
                shared: self.shared,
                loss: self.loss,
                ..CABLE
            };
            let screen = if self.video {
                Screen::Moving
            } else {
                Screen::Off
            };
            let mut rig = Rig::new(&case, screen);
            let data = rig.sample(&case, (self.mbps, WARMUP + MEASURE), MEASURE * SECOND);
            assert_eq!(data.ended, None, "{}", self.label);
            if self.video {
                assert_eq!(name(data.shape), FULL);
                assert!(data.frames >= MEASURE as usize * 50);
            }
            assert!(data.motion.len() >= MEASURE as usize * 990);
            assert!(data.keys.len() >= MEASURE as usize * 19);
            assert!(!data.round_trip.is_empty());
            skipped +=
                data.worst.len() + data.worst_key.len() - data.motion.len() - data.keys.len();
            motion.extend(&data.motion);
            keys.extend(&data.keys);
            frames.extend(&data.ages);
            rtt.extend(&data.round_trip);
            losses += data.lost;
        }
        report.discarded = skipped as u64;
        report = report.with("pacotes perdidos, incluindo aquecimento", losses);
        report.add("pulsos, ida e volta", &rtt, None);
        report.add("movimento até a aplicação", &motion, None);
        report.add("tecla até a aplicação", &keys, None);
        if self.video {
            report.add("captura até a chegada", &frames, None);
        }
        report
    }
}

#[test]
#[ignore = "25 sessões de 150 s em relógio virtual"]
fn perfis_de_entrada_e_video() {
    let profiles = [
        LAN,
        Profile {
            label: "B2",
            mbps: 100,
            shared: true,
            delay: 2 * MS,
            jitter: 10 * MS,
            loss: 0.01,
            ..LAN
        },
        Profile {
            label: "B5",
            video: true,
            ..LAN
        },
        Profile {
            label: "B7",
            delay: 20 * MS,
            ..LAN
        },
        Profile {
            label: "Variação de 30 ms",
            mbps: 100,
            shared: true,
            delay: 2 * MS,
            jitter: 30 * MS,
            loss: 0.03,
            ..LAN
        },
    ];
    for profile in profiles {
        let report = profile.measure();
        println!("{report}");
        println!(
            "Transições e movimentos descartados no aquecimento: {}",
            report.discarded
        );
    }
}
