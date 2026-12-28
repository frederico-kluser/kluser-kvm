//! B5. O mesmo relógio marca os pixels da fonte sintética e a leitura de Screen.
//! Não altera o protocolo da sessão e não tem acesso a uma tela da máquina.
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use gst::prelude::*;
use kkvm_lab::{Report, Samples, scene};
use kkvm_media::Studio;
use kkvm_media_linux::clock;
use kkvm_workbench::{A, press, release};

use super::continua::Pair;

const SIZE: (u32, u32) = (1920, 1080);
const MS: Duration = Duration::from_millis(1);
const STEP: Duration = Duration::from_millis(100);

/// O mesmo desenho de scene::bgra. Preencher uma linha de cada bloco e copiar
/// as demais evita recalcular dois milhões de cores a cada quadro.
fn paint(bytes: &mut [u8], number: u32, motion: Option<u32>) {
    const CELL: usize = 120;
    const STRIDE: usize = 16 * CELL * 4;
    for (row, band) in bytes
        .as_chunks_mut::<{ STRIDE * CELL }>()
        .0
        .iter_mut()
        .enumerate()
    {
        let (start, rest) = band.split_at_mut(STRIDE);
        for (col, block) in start
            .as_chunks_mut::<{ CELL * 4 }>()
            .0
            .iter_mut()
            .enumerate()
        {
            let [r, g, b] = scene::pixel((col * CELL) as u32, (row * CELL) as u32, SIZE, number);
            for pixel in block.as_chunks_mut::<4>().0 {
                pixel.copy_from_slice(&[b, g, r, 255]);
            }
        }
        for line in rest.as_chunks_mut::<STRIDE>().0 {
            line.copy_from_slice(start);
        }
        let Some(index) = motion else { continue };
        // Faixas em movimento acima e abaixo do centro que guarda o número.
        // Cada faixa tem um padrão novo. Assim a compressão tem trabalho
        // contínuo, mesmo quando dois números consecutivos diferem pouco.
        for (part, strip) in band
            .as_chunks_mut::<{ STRIDE * 8 }>()
            .0
            .iter_mut()
            .enumerate()
        {
            if (1..14).contains(&part) {
                continue;
            }
            let (top, remaining) = strip.split_at_mut(STRIDE);
            let mut state = index
                .wrapping_mul(12347)
                .wrapping_add((row * 15 + part) as u32);
            for block in top.as_chunks_mut::<{ 4 * 24 }>().0 {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                let value = (state >> 24) as u8;
                for pixel in block.as_chunks_mut::<4>().0 {
                    *pixel = [value, value, value, 255];
                }
            }
            for line in remaining.as_chunks_mut::<STRIDE>().0 {
                line.copy_from_slice(top);
            }
        }
    }
}

#[test]
fn a_fonte_escreve_a_hora_e_o_complemento_dela_nos_pixels() {
    let mut bytes = vec![0; (SIZE.0 * SIZE.1 * 4) as usize];
    let mark = 0x5e81_0bd3;
    paint(&mut bytes, mark, Some(1));
    let read = scene::read(SIZE, |x, y| {
        let i = ((y * SIZE.0 + x) * 4) as usize;
        [bytes[i + 2], bytes[i + 1], bytes[i]]
    });
    assert_eq!(read, Ok(mark));
}

/// O sink do PipeWire pode bloquear ao voltar a Null depois da saída do leitor.
/// Um processo por fonte deixa o ensaio encerrá-la pelo canal, inclusive se o
/// processo da bancada desaparecer. Só publica imagens sintéticas.
#[test]
#[ignore = "auxiliar do perfil B5, iniciado por Source"]
fn gerar_fonte() {
    assert_eq!(std::env::var("KKVM_FONTE").as_deref(), Ok("numerada"));
    let trial: u32 = std::env::var("KKVM_REPETICAO").unwrap().parse().unwrap();
    let epoch: u64 = std::env::var("KKVM_ORIGEM").unwrap().parse().unwrap();
    let moving = std::env::var("KKVM_MOVIMENTO").unwrap() == "true";
    gst::init().unwrap();
    let name = format!("kkvm-numbered-{trial}");
    let index = AtomicU32::new(0);
    let pipeline = gst::parse::launch(&format!(
            r#"videotestsrc is-live=true pattern=black ! video/x-raw,format=BGRx,width=1920,height=1080,framerate=60/1 ! identity name=clock ! pipewiresink mode=provide stream-properties="props,node.name={name},media.class=Video/Source,media.role=Screen""#
        )).unwrap().downcast::<gst::Pipeline>().unwrap();
    let pad = pipeline
        .by_name("clock")
        .unwrap()
        .static_pad("src")
        .unwrap();
    pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
        let Some(buffer) = info.buffer_mut() else {
            return gst::PadProbeReturn::Drop;
        };
        let Ok(mut frame) = buffer.make_mut().map_writable() else {
            return gst::PadProbeReturn::Drop;
        };
        if frame.len() != (SIZE.0 * SIZE.1 * 4) as usize {
            return gst::PadProbeReturn::Drop;
        }
        // A origem é comum aos processos, renovada a cada repetição.
        let mark = (clock::now().saturating_sub(epoch) / 1_000) as u32;
        let motion = moving.then(|| index.fetch_add(1, Ordering::Relaxed));
        paint(frame.as_mut_slice(), mark, motion);
        gst::PadProbeReturn::Ok
    })
    .unwrap();
    pipeline.set_state(gst::State::Playing).unwrap();
    let mut byte = [0];
    assert_eq!(std::io::stdin().read(&mut byte).unwrap(), 0);
    // Não espere o destrutor do pipeline se o leitor já saiu.
    std::process::exit(0)
}

struct Source {
    child: Child,
    origin: Instant,
    name: String,
}

impl Source {
    fn start(trial: u32, moving: bool) -> Self {
        let origin = Instant::now();
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "perfil::gerar_fonte"])
            .env("KKVM_REPETICAO", trial.to_string())
            .env("KKVM_ORIGEM", clock::from_instant(origin).to_string())
            .env("KKVM_MOVIMENTO", moving.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        Self {
            child,
            origin,
            name: format!("kkvm-numbered-{trial}"),
        }
    }

    fn finish(mut self) {
        assert!(
            self.child.try_wait().unwrap().is_none(),
            "a fonte parou antes da sessão"
        );
        drop(self.child.stdin.take());
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert!(status.success(), "a fonte não terminou normalmente");
                return;
            }
            sleep(10 * MS);
        }
        panic!("a fonte não terminou em dois segundos");
    }

    fn node(&self) -> super::Stream {
        for _ in 0..100 {
            let output = Command::new("pw-dump").output().unwrap();
            assert!(output.status.success());
            let nodes: Vec<serde_json::Value> = serde_json::from_slice(&output.stdout).unwrap();
            for node in nodes {
                let props = &node["info"]["props"];
                if props["node.name"] == self.name {
                    let id = node["id"].as_u64().unwrap().try_into().unwrap();
                    let serial = props["object.serial"].as_u64().unwrap();
                    return super::Stream {
                        node: id,
                        serial,
                        size: (SIZE.0 as i32, SIZE.1 as i32),
                    };
                }
            }
            sleep(50 * MS);
        }
        panic!("o PipeWire privado não publicou a fonte numerada");
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        // Também recolher a fonte se alguma verificação da sessão falhar.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Default)]
struct Measurements {
    keys: Samples,
    pictures: Samples,
    full: usize,
    repeated: usize,
    skipped: usize,
}

impl Measurements {
    fn measure(&mut self, pair: &Pair, source: Option<&Source>, seconds: u32) {
        let start = Instant::now();
        let mut next = start;
        let mut frame = pair
            .screen
            .as_ref()
            .map_or(0, |s| s.latest().expect("imagem").0);
        let mut checkpoint = start + Duration::from_secs(10);
        let mut last = (self.pictures.len(), self.full);
        let mut previous = None;
        let mut pending = None;
        let mut edges = Vec::new();
        let end = start + Duration::from_secs(seconds.into());
        while Instant::now() < end || pending.is_some() {
            pair.active();
            let now = Instant::now();
            if now < end && now >= next && pending.is_none() {
                pending = Some(now);
                pair.one.desk.tap(A);
                next += STEP;
            }
            edges.extend(pair.two.desk.seen());
            if let Some(sent) = pending {
                assert!(sent.elapsed() < Duration::from_secs(1));
                if edges.len() >= 2 {
                    assert_eq!(edges, [press(A), release(A)]);
                    self.keys.add(sent.elapsed());
                    edges.clear();
                    pending = None;
                }
            }
            if let Some(screen) = &pair.screen {
                let (id, picture) = screen.latest().expect("imagem");
                if id != frame {
                    let source = source.expect("uma imagem exige uma fonte");
                    let elapsed = source.origin.elapsed();
                    let size = (picture.width, picture.height);
                    let number = scene::read(size, |x, y| picture.rgb(x, y)).expect("cena íntegra");
                    if let Some(last) = previous {
                        assert!(number >= last, "a imagem não volta no tempo");
                        self.skipped += (id - frame - 1) as usize;
                    }
                    let produced = source.origin + Duration::from_micros(number.into());
                    if produced < start {
                        // Um quadro ainda em trânsito pertence ao aquecimento.
                        frame = id;
                        previous = Some(number);
                        continue;
                    }
                    if previous == Some(number) {
                        self.repeated += 1;
                    } else {
                        self.pictures
                            .add(elapsed - Duration::from_micros(number.into()));
                        self.full += usize::from(size == SIZE);
                    }
                    frame = id;
                    previous = Some(number);
                }
            }
            if pair.screen.is_some() && now >= checkpoint {
                println!(
                    "Quadros novos em dez segundos {}, deles em 1080p {}",
                    self.pictures.len() - last.0,
                    self.full - last.1
                );
                assert!(
                    self.pictures.len() > last.0,
                    "dez segundos sem uma cena nova"
                );
                last = (self.pictures.len(), self.full);
                checkpoint += Duration::from_secs(10);
            }
            sleep(MS);
        }
        assert!(edges.is_empty());
    }
}

pub(super) fn run(studio: Arc<dyn Studio>, stream: &Mutex<Option<super::Stream>>) -> u32 {
    let moving = match std::env::var("KKVM_CENA_VIDEO").as_deref() {
        Ok("numero") => false,
        Ok("movimento") | Err(_) => true,
        _ => panic!("cena desconhecida"),
    };
    let (trials, warmup, seconds) = match std::env::var("KKVM_PERFIL_VIDEO").as_deref() {
        Ok("curto") => (2, 2, 5),
        Ok("amostra") => (1, 30, 120),
        Ok("completo") => (5, 30, 120),
        _ => panic!("use ci/imagem-linux.sh"),
    };
    let mut report = Report::new("B5, duas mesas no mesmo Linux", 0)
        .with("fonte", "1920 × 1080 a 60 Hz")
        .with("movimento nas faixas", moving)
        .with("intervalo de consulta (ms)", 1);
    let render = match std::env::var("KKVM_SUPERFICIE").as_deref() {
        Ok("1") => true,
        Ok("0") | Err(_) => false,
        _ => panic!("use 0 ou 1 em KKVM_SUPERFICIE"),
    };
    let mut surface = Samples::default();
    report.trials = trials;
    report.warmup_ms = u64::from(warmup) * 1_000;
    let mut off = Measurements::default();
    let mut on = Measurements::default();
    for trial in 0..trials {
        // Alternar a ordem de uma repetição para a outra.
        for video in [trial % 2 == 0, trial % 2 != 0] {
            // Cada aceite publica um novo nó, como o portal de uma sessão
            // nova. Não há fonte nem custo de geração na prova sem imagem.
            let source = video.then(|| Source::start(trial, moving));
            *stream.lock().unwrap() = source.as_ref().map(Source::node);
            let pair = Pair::start(studio.clone(), video);
            let panel = render
                .then(|| super::superficie::Panel::start(&pair, source.as_ref().map(|s| s.origin)));
            let mut discarded = Measurements::default();
            discarded.measure(&pair, source.as_ref(), warmup);
            report.discarded += (discarded.pictures.len() + discarded.keys.len()) as u64;
            let samples = if video { &mut on } else { &mut off };
            let before = samples.keys.len();
            let frames = samples.pictures.len();
            let start = Instant::now();
            samples.measure(&pair, source.as_ref(), seconds);
            if let Some(panel) = panel {
                let count = surface.len();
                report.discarded += panel.finish(&pair, start, &mut surface);
                assert_eq!(surface.len() > count, video);
            }
            pair.stop();
            stream.lock().unwrap().take();
            if let Some(source) = source {
                source.finish();
            }
            assert_eq!(samples.keys.len() - before, (seconds * 10) as usize);
            let received = samples.pictures.len() - frames;
            assert_eq!(received > 0, video);
            println!(
                "Repetição {}, vídeo {video}, quadros novos {received}",
                trial + 1
            );
        }
    }
    report.add("tecla até a soltura em B, sem imagem", &off.keys, None);
    report.add("tecla até a soltura em B, com imagem", &on.keys, None);
    report.add("fonte até a imagem decodificada", &on.pictures, None);
    if render {
        report.add(
            "fonte até o visor desenhado e lido de volta",
            &surface,
            None,
        );
    }
    println!("{report}");
    println!(
        "Novos em 1080p {}, repetidos {}, não lidos {}, diferença p95 da entrada {:.2} µs",
        on.full,
        on.repeated,
        on.skipped,
        on.keys.summary().p95_us - off.keys.summary().p95_us
    );
    trials
}
