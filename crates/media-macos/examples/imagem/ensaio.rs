//! Os ensaios. Como no aplicativo, a thread principal fica com o laço da interface, e tudo vem de outra.

use std::panic;
use std::thread;
use std::time::{Duration, Instant};

use dispatch2::DispatchQueue;
use kkvm_lab::Samples;
use kkvm_media::{
    Area, Closer, Coded, End, Format, Picture, Quality, Shared, Sharing, Studio, Watched,
};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};

use crate::cena::Scene;
use crate::comum::{LONG, Meter, Viewer, now, output, until, wait};

/// Quanto uma pessoa pode demorar no seletor.
const CHOICE: Duration = Duration::from_secs(120);

type Outcome<T = ()> = Result<T, String>;

pub fn main() {
    let mtm = MainThreadMarker::new().expect("thread principal");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    thread::spawn(|| {
        let outcome = panic::catch_unwind(rehearse).unwrap_or_else(|_| Err("pânico".into()));
        match &outcome {
            Ok(()) => println!("CERTO"),
            Err(why) => println!("ERRADO: {why}"),
        }
        std::process::exit(i32::from(outcome.is_err()));
    });
    app.run();
}

fn rehearse() -> Outcome {
    let mut words = std::env::args().skip(1);
    let mode = words.next().unwrap_or_default();
    let count = words.next().and_then(|word| word.parse().ok());
    let time = Duration::from_secs(count.unwrap_or(20));
    let studio = kkvm_media_macos::studio();
    let formats = (studio.encodes(), studio.decodes());
    println!("comprime {:?} e abre {:?}", formats.0, formats.1);
    match mode.as_str() {
        "tela" => screen(&*studio, time),
        "cena" => scene(&*studio, time),
        "repetir" => repeat(&*studio, count.unwrap_or(50)),
        "trocar" => replace(&*studio),
        "desistir" => give_up(&*studio),
        _ => {
            Err("use tela <segundos>, cena <segundos>, repetir <vezes>, trocar ou desistir".into())
        }
    }
}

/// Um compartilhamento depois da escolha, com quem assiste ao lado.
struct Show {
    sharing: Sharing,
    closer: Closer,
    viewer: Viewer,
    area: Option<Area>,
}

impl Show {
    /// Abre o seletor e espera a escolha.
    fn open(studio: &dyn Studio) -> Outcome<Self> {
        let (sharing, outlet) = Sharing::new();
        let closer = studio.share(Format::H264, outlet);
        let area = match wait(CHOICE, sharing.next(false)) {
            Shared::Chosen(area) => area,
            Shared::Ended(why) => return Err(ended(why)),
            Shared::Frame(_) => return Err("um quadro antes da escolha".into()),
        };
        sharing.begin();
        Ok(Self {
            sharing,
            closer,
            viewer: Viewer::new(studio),
            area,
        })
    }

    /// O próximo quadro. Se o monitor muda, quem assiste fica sabendo na hora.
    fn frame(&mut self) -> Outcome<Coded> {
        loop {
            match wait(LONG, self.sharing.next(true)) {
                Shared::Frame(frame) => return Ok(frame),
                Shared::Ended(why) => return Err(ended(why)),
                Shared::Chosen(area) => {
                    println!("o monitor mudou, lugar conhecido: {}", area.is_some());
                    self.area = area;
                    self.sharing.begin();
                }
            }
        }
    }

    /// A próxima imagem, aberta.
    fn see(&mut self) -> Outcome<Picture> {
        let frame = self.frame()?;
        self.viewer.push(frame, true);
        Ok(self.viewer.see().1)
    }

    fn close(self) -> Duration {
        let start = Instant::now();
        drop(self.closer);
        start.elapsed()
    }
}

fn ended(why: End) -> String {
    format!("encerrado, {why:?}")
}

fn screen(studio: &dyn Studio, time: Duration) -> Outcome {
    let mut show = Show::open(studio)?;
    println!("lugar conhecido: {}", show.area.is_some());
    measure(&mut show, None, time)?;
    finish(show)
}

fn scene(studio: &dyn Studio, time: Duration) -> Outcome {
    let mut show = Show::open(studio)?;
    let area = show.area.ok_or("não se sabe onde o monitor está")?;
    let scene = Scene::open(area).ok_or("a cena não abriu")?;
    // Até a janela aparecer.
    let limit = Instant::now() + LONG;
    loop {
        match scene.read(&show.see()?) {
            Ok(_) => break,
            Err(why) if Instant::now() > limit => return Err(why),
            Err(_) => {}
        }
    }
    measure(&mut show, Some(&scene), time)?;
    // A reserva, para uma rede ou um computador que não aguentam o resto.
    let small = Quality {
        rate: 30,
        pixels: 1_280 * 720,
        ..Quality::FULL
    };
    println!("agora com até 1280 × 720 a 30");
    show.sharing.tune(small);
    let fits = |picture: Picture| picture.width * picture.height <= small.pixels;
    until(|| show.see().is_ok_and(fits));
    measure(&mut show, Some(&scene), time)?;
    stall(&mut show)?;
    lose(&mut show, &scene)?;
    finish(show)
}

/// Assiste por algum tempo, e mede.
fn measure(show: &mut Show, scene: Option<&Scene>, time: Duration) -> Outcome {
    let mut compressed = Samples::default();
    let mut opened = Samples::default();
    let mut seen = Samples::default();
    let (mut keys, mut bytes, mut size) = (0, 0, (0, 0));
    let (mut last, mut wrong) = (0, Vec::new());
    let [.., memory] = in_use();
    let meter = Meter::start();
    // Os que esperaram enquanto isso.
    for _ in 0..3 {
        show.see()?;
    }
    let start = Instant::now();
    while start.elapsed() < time {
        let frame = show.frame()?;
        compressed.add(frame.at.elapsed());
        keys += u32::from(frame.key);
        bytes += frame.bytes.len();
        let start = Instant::now();
        show.viewer.push(frame, true);
        let (_, picture) = show.viewer.see();
        opened.add(start.elapsed());
        if size != (picture.width, picture.height) {
            size = (picture.width, picture.height);
            println!("imagens de {} × {}", size.0, size.1);
        }
        let Some(scene) = scene else { continue };
        match scene.read(&picture) {
            Ok(number) if number >= last => {
                last = number;
                seen.add(scene.age(number).unwrap_or_default());
            }
            Ok(number) => wrong.push(format!("{number} depois de {last}")),
            Err(why) => wrong.push(why),
        }
    }
    let seconds = start.elapsed().as_secs_f64();
    println!("  da tela ao quadro comprimido: {}", compressed.summary());
    println!("  do quadro à imagem aberta:    {}", opened.summary());
    if scene.is_some() {
        println!("  da janela à imagem aberta:    {}", seen.summary());
    }
    println!(
        "  {:.1} quadros por segundo, {keys} inteiros, {:.1} Mbit/s",
        compressed.len() as f64 / seconds,
        bytes as f64 * 8.0 / seconds / 1e6,
    );
    println!("  {}", meter.summary());
    let [.., after] = in_use();
    println!("  memória: {memory} MB no começo e {after} MB no fim");
    match wrong.first() {
        Some(first) => Err(format!("{} imagens erradas, como {first}", wrong.len())),
        None => Ok(()),
    }
}

/// A rede para por 2 s. O que se comprimiu antes ainda vale, e o seguinte tem de ser recente.
fn stall(show: &mut Show) -> Outcome {
    thread::sleep(Duration::from_secs(2));
    for old in 0..=2 {
        let frame = show.frame()?;
        let age = frame.at.elapsed();
        show.viewer.push(frame, true);
        show.viewer.see();
        if age < Duration::from_secs(1) {
            println!(
                "rede parada por 2 s: {old} quadros antigos, e o seguinte com {} ms",
                age.as_millis()
            );
            return Ok(());
        }
    }
    Err("a rede parada acumulou quadros".into())
}

/// Um quadro se perde, e quem assiste pede um inteiro.
fn lose(show: &mut Show, scene: &Scene) -> Outcome {
    let start = Instant::now();
    show.frame()?;
    let next = show.frame()?;
    show.viewer.push(next, false);
    if show.viewer.news() != Watched::NeedKey {
        return Err("a falta não foi notada".into());
    }
    show.sharing.refresh();
    loop {
        let frame = show.frame()?;
        let key = frame.key;
        show.viewer.push(frame, true);
        if key {
            scene.read(&show.viewer.see().1)?;
            println!(
                "um quadro perdido: imagem de volta em {} ms",
                start.elapsed().as_millis()
            );
            return Ok(());
        }
    }
}

/// Encerra na thread da interface, como quando a pessoa fecha o programa.
fn finish(show: Show) -> Outcome {
    let mut took = Duration::ZERO;
    DispatchQueue::main().exec_sync(|| took = show.close());
    println!(
        "captura encerrada em {} ms: o indicador do sistema apagou?",
        took.as_millis()
    );
    thread::sleep(Duration::from_secs(5));
    if took > Duration::from_millis(500) {
        return Err("a interface ficou presa".into());
    }
    Ok(())
}

fn repeat(studio: &dyn Studio, times: u64) -> Outcome {
    let mut closing = Samples::default();
    let mut first = None;
    for time in 1..=times {
        let mut show = Show::open(studio)?;
        show.see()?;
        closing.add(show.close());
        // As primeiras vezes trazem o que o sistema guarda até o programa acabar.
        if time == times.min(5) {
            first = Some(settled());
        }
    }
    let last = settled();
    let first = first.unwrap_or(last);
    println!("  encerrar: {}", closing.summary());
    for (name, first, last) in [
        ("threads", first[0], last[0]),
        ("arquivos", first[1], last[1]),
        ("portas do sistema", first[2], last[2]),
        ("MB de memória", first[3], last[3]),
    ] {
        println!("  {name}: {first} no começo, {last} no fim");
    }
    // Uma sobra por vez passaria longe disto.
    let grew = |index: usize| last[index] > first[index] + times / 4;
    if grew(0) || grew(1) || grew(2) {
        return Err("sobrou alguma coisa".into());
    }
    Ok(())
}

/// O que continua em uso depois de o sistema terminar o que ficou para depois.
fn settled() -> [u64; 4] {
    thread::sleep(Duration::from_secs(3));
    in_use()
}

/// O que este processo usa: threads, arquivos, portas do sistema e MB de memória.
fn in_use() -> [u64; 4] {
    let files = std::fs::read_dir("/dev/fd").map_or(0, Iterator::count) as u64;
    let me = std::process::id().to_string();
    let text = output("top", &["-l", "1", "-stats", "th,ports,mem", "-pid", &me]);
    let row = text.lines().last().unwrap_or_default();
    let number = |column: usize| {
        let word = row.split_whitespace().nth(column).unwrap_or_default();
        let digits = word
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(word.len());
        let value: u64 = word[..digits].parse().unwrap_or(0);
        match word[digits..].chars().next() {
            Some('K') => value / 1_024,
            Some('G') => value * 1_024,
            _ => value,
        }
    };
    [number(0), files, number(1), number(2)]
}

/// Pede de novo antes de encerrar, como quem para e recomeça depressa. O fim do primeiro não pode atingir o
/// segundo.
fn replace(studio: &dyn Studio) -> Outcome {
    let mut first = Show::open(studio)?;
    first.see()?;
    let mut second = Show::open(studio)?;
    println!(
        "primeira captura encerrada em {} ms",
        first.close().as_millis()
    );
    for _ in 0..5 {
        second.see()?;
    }
    finish(second)
}

/// Encerra com o seletor aberto.
fn give_up(studio: &dyn Studio) -> Outcome {
    let (sharing, outlet) = Sharing::new();
    let closer = studio.share(Format::H264, outlet);
    println!("não escolha nada ainda");
    thread::sleep(Duration::from_secs(4));
    let start = Instant::now();
    drop(closer);
    println!("encerrado em {} ms", start.elapsed().as_millis());
    let end = wait(LONG, sharing.next(true));
    if end != Shared::Ended(End::Cancelled) {
        return Err(format!("{end:?}"));
    }
    println!("se o seletor ainda estiver na tela, escolha um monitor nele");
    thread::sleep(Duration::from_secs(10));
    match now(sharing.next(true)) {
        Some(more) => Err(format!("depois do fim veio {more:?}")),
        None => Ok(()),
    }
}
