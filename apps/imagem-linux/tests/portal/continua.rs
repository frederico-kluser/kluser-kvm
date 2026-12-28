//! Uma sessão contínua no laboratório. A fonte é o PipeWire privado, os dispositivos são
//! simulados e a imagem termina na fila da janela, antes da apresentação em um monitor.
use std::collections::BTreeSet;
use std::fs;
use std::sync::Arc;
use std::time::{Duration, Instant};

use kkvm_engine::{Command, Engine, ImageStage, Stage};
use kkvm_ipc::Rehearsal;
use kkvm_lab::Samples;
use kkvm_media::{Screen, Studio};
use kkvm_session::{Grants, Limits};
use kkvm_wire::PointerMode;
use kkvm_workbench::{A, Computer, EXIT, group, press, release, until};

/// Soma do RSS do ensaio e dos auxiliares de imagem. Páginas compartilhadas podem contar duas vezes.
fn resident() -> u64 {
    let mut processes = BTreeSet::from([std::process::id()]);
    for thread in fs::read_dir("/proc/self/task").unwrap().flatten() {
        if let Ok(children) = fs::read_to_string(thread.path().join("children")) {
            processes.extend(
                children
                    .split_whitespace()
                    .filter_map(|n| n.parse::<u32>().ok()),
            );
        }
    }
    processes
        .into_iter()
        .filter_map(|pid| {
            let info = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
            let rss = info.lines().find_map(|line| line.strip_prefix("VmRSS:"))?;
            rss.split_whitespace().next()?.parse::<u64>().ok()
        })
        .sum()
}

pub struct Pair {
    pub one: Computer,
    pub two: Computer,
    a: Engine,
    b: Engine,
    pub screen: Option<Screen>,
}

impl Pair {
    pub fn start(studio: Arc<dyn Studio>, video: bool) -> Self {
        let [(one, mut here), (two, mut there)] = group(["Mesa", "Sala"], Limits::default());
        here.studio = Some(studio.clone());
        there.studio = Some(studio);
        let a = Engine::start(here).unwrap();
        let b = Engine::start(there).unwrap();
        let beat = || {
            a.beat();
            b.beat();
        };
        let stage = |side: &Engine, at| side.view().session.as_ref().is_some_and(|s| s.stage == at);
        let live = |side: &Engine| {
            side.view()
                .session
                .as_ref()
                .is_some_and(|s| s.image.stage == ImageStage::Live)
        };
        b.ask(Command::Receive { pairing: false });
        until("formatos e recepção", || {
            beat();
            a.view().can_watch && b.view().can_show && b.view().receiving.is_some()
        });
        a.ask(Command::Connect {
            peer: two.id,
            at: Some(b.view().receiving.as_ref().unwrap().addresses[0]),
            video,
        });
        until("convite", || {
            beat();
            stage(&b, Stage::Invited)
        });
        b.ask(Command::Decide(Some(Grants { input: true, video })));
        until("sessão e imagem combinada", || {
            beat();
            if video {
                for side in [&b, &a] {
                    if let Some(why) = side.view().session.as_ref().and_then(|s| s.image.ended) {
                        panic!("imagem encerrada antes do controle: {why:?}");
                    }
                }
            }
            stage(&a, Stage::Ready) && stage(&b, Stage::Ready) && (!video || live(&a) && live(&b))
        });
        let screen = a.view().session.as_ref().unwrap().image.screen.clone();
        assert_eq!(screen.is_some(), video);
        a.ask(Command::Rehearse);
        until("ensaio", || {
            beat();
            a.view()
                .session
                .as_ref()
                .is_some_and(|s| s.rehearsal == Some(Rehearsal::Listening))
        });
        one.desk.tap(EXIT);
        until("saída", || {
            beat();
            a.view().session.as_ref().is_some_and(|s| s.proven)
        });
        a.ask(Command::Arm(PointerMode::Relative));
        until("controle", || {
            beat();
            stage(&a, Stage::Active) && stage(&b, Stage::Active)
        });

        Self {
            one,
            two,
            a,
            b,
            screen,
        }
    }

    pub fn view(&self) -> Arc<kkvm_engine::Snapshot> {
        self.a.view()
    }

    pub fn beat(&self) {
        self.a.beat();
        self.b.beat();
    }

    pub fn active(&self) {
        self.beat();
        for side in [&self.a, &self.b] {
            assert!(
                side.view()
                    .session
                    .as_ref()
                    .is_some_and(|s| s.stage == Stage::Active)
            );
        }
    }

    pub fn stop(self) {
        self.one.desk.tap(EXIT);
        until("saída local e remota", || {
            self.beat();
            self.a.view().session.is_none() && self.b.view().session.is_none()
        });
        assert!(self.one.desk.pressed().is_empty() && self.two.desk.pressed().is_empty());
    }
}

pub fn run(studio: Arc<dyn Studio>, duration: Duration) {
    let pair = Pair::start(studio, true);
    let Pair {
        one, two, screen, ..
    } = &pair;
    let screen = screen.as_ref().unwrap();
    let mut frames = screen.latest().expect("imagem inicial").0;
    let mut input = Samples::default();
    let mut rss = Vec::new();
    let mut frozen = 0;
    let mut total = 0;
    let start = Instant::now();
    let mut second = 0;
    while start.elapsed() < duration {
        pair.active();
        if start.elapsed().as_secs() >= second {
            let now = Instant::now();
            one.desk.tap(A);
            let mut edges = Vec::new();
            until("tecla no aplicativo simulado", || {
                pair.beat();
                edges.extend(two.desk.seen());
                edges.len() >= 2
            });
            assert_eq!(edges, [press(A), release(A)]);
            input.add(now.elapsed());
            let current = screen.latest().expect("imagem durante a sessão").0;
            total += current - frames;
            if second > 0 && frames == current {
                frozen += 1;
            }
            frames = current;
            if second.is_multiple_of(10) {
                rss.push(resident());
            }
            second += 1;
            if second.is_multiple_of(300) {
                println!("Amostras {second}, quadros {total}, intervalos sem avanço {frozen}");
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    pair.stop();
    let result = input.summary();
    println!(
        "Amostras {}, quadros {total}, intervalos sem avanço {frozen}, entrada p50 {} µs, p95 {} µs, p99 {} µs",
        result.count, result.p50_us, result.p95_us, result.p99_us
    );
    let percentiles = |samples: &[u64]| {
        let mut sorted = samples.to_vec();
        sorted.sort();
        (
            sorted[(sorted.len() - 1) / 2],
            sorted[(sorted.len() * 95).div_ceil(100) - 1],
        )
    };
    for chunk in rss.chunks(60) {
        let (median, high) = percentiles(chunk);
        println!(
            "RSS em KiB, amostras {}, p50 {median}, p95 {high}",
            chunk.len()
        );
    }
    assert!(total > second && frozen <= second / 100);
}
