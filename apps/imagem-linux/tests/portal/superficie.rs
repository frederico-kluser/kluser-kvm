//! Desenha o painel da sessão em outra thread. A leitura dos pixels inclui a
//! cópia de volta da GPU, e não mede um monitor físico ou a varredura dele.
use std::ops::Range;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::thread::{JoinHandle, sleep, spawn};
use std::time::{Duration, Instant};

use kkvm_lab::Samples;
use kkvm_workbench::surface::Surface;

use super::continua::Pair;

const INTERVAL: Duration = Duration::from_millis(200);

struct Reading {
    began: Instant,
    ready: Instant,
    picture: Option<(Instant, (u32, u32))>,
}

pub(super) struct Panel {
    stop: Sender<()>,
    worker: JoinHandle<Vec<Reading>>,
}

impl Panel {
    pub fn start(pair: &Pair, origin: Option<Instant>) -> Self {
        let view = pair.view();
        let (stop, closing) = channel();
        let worker = spawn(move || {
            let mut panel = Surface::new(view);
            let mut readings = Vec::new();
            loop {
                let start = Instant::now();
                let seen = panel.read("Tela de Sala");
                let ready = Instant::now();
                assert_eq!(
                    seen.is_some(),
                    origin.is_some(),
                    "visor sem permissão ou ausente"
                );
                let picture = seen.map(|(micros, size)| {
                    (origin.unwrap() + Duration::from_micros(micros.into()), size)
                });
                readings.push(Reading {
                    began: start,
                    ready,
                    picture,
                });
                let left = INTERVAL.saturating_sub(start.elapsed());
                if closing.recv_timeout(left) != Err(RecvTimeoutError::Timeout) {
                    return readings;
                }
            }
        });
        Self { stop, worker }
    }

    pub fn finish(
        self,
        pair: &Pair,
        Range { start, end }: Range<Instant>,
        into: &mut Samples,
        cost: &mut Samples,
    ) -> u64 {
        let closing = Instant::now();
        let _ = self.stop.send(());
        while !self.worker.is_finished() {
            assert!(
                closing.elapsed() < Duration::from_secs(10),
                "o visor travou"
            );
            pair.active();
            sleep(Duration::from_millis(5));
        }

        let (mut frames, mut full, mut discarded, mut previous) = (0, 0, 0, None);
        let mut sizes = std::collections::BTreeMap::<_, usize>::new();
        for Reading {
            began,
            ready,
            picture,
        } in self.worker.join().expect("desenho do painel")
        {
            if began < start || ready >= end {
                discarded += 1;
                continue;
            }
            if let Some((made, size)) = picture {
                assert!(made <= ready, "relógio da cena no futuro");
                if made < start || previous == Some(made) {
                    discarded += 1;
                    continue;
                }
                assert!(previous.is_none_or(|last| made > last), "a imagem voltou");
                previous = Some(made);
                into.add(ready - made);
                full += usize::from(size == (1920, 1080));
                *sizes.entry(size).or_default() += 1;
            }
            // O custo da mesma leitura inclui desenhar e conferir os pixels.
            // Ele já está na latência desde a fonte, não se somam os percentis.
            cost.add(ready - began);
            frames += 1;
        }
        println!("Leituras úteis do painel {frames}, visor em 1080p {full}");
        for ((width, height), count) in sizes {
            println!("Visor de {width} × {height}, {count} leituras");
        }
        assert!(frames > 0, "nenhuma leitura do painel no intervalo útil");
        discarded
    }
}
