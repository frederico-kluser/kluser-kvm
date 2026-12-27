//! Medidas. Só contagens e tempos.
//!
//! `cargo test --release -p kkvm-media-windows -- --ignored --nocapture --test-threads=1 medir`

use kkvm_media::{Area, Format, Quality, Shared, Studio, fit};
use windows::Win32::Foundation::{CloseHandle, FILETIME};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{
    GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources, GetProcessHandleCount,
    GetProcessTimes,
};

use super::canvas::{Canvas, monitor};
use super::codec::Press;
use super::share::Show;
use super::*;
use crate::win::System;
use crate::win::decoder::Decoder;
use crate::win::picker::frames;

/// Mediana, p95 e p99.
pub struct Times(Vec<Duration>);

impl Times {
    fn new(mut all: Vec<Duration>) -> Self {
        all.sort_unstable();
        Self(all)
    }
}

impl std::fmt::Display for Times {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let at = |part: usize| self.0[(self.0.len() * part / 100).min(self.0.len() - 1)];
        let [half, most, nearly] = [50, 95, 99].map(|part| at(part).as_secs_f64() * 1_000.0);
        write!(f, "{half:.2} / {most:.2} / {nearly:.2} ms")
    }
}

/// O que este programa ocupa.
#[derive(Clone, Copy, Debug)]
struct Usage {
    threads: usize,
    handles: u32,
    /// Janelas, temporizadores e afins, e objetos de desenho.
    user: u32,
    gdi: u32,
    memory: usize,
}

impl Usage {
    fn now() -> Self {
        // SAFETY: só perguntas sobre este processo, em estruturas que dizem o próprio tamanho.
        unsafe {
            let me = GetCurrentProcess();
            let mut handles = 0;
            GetProcessHandleCount(me, &mut handles).expect("contagem");
            let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
            let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
            let place = (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>();
            GetProcessMemoryInfo(me, place, size).expect("memória");
            let list = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0).expect("threads");
            let mut entry = THREADENTRY32 {
                dwSize: size_of::<THREADENTRY32>() as u32,
                ..Default::default()
            };
            let mut threads = 0;
            let mut more = Thread32First(list, &mut entry);
            while more.is_ok() {
                threads += usize::from(entry.th32OwnerProcessID == std::process::id());
                more = Thread32Next(list, &mut entry);
            }
            let _ = CloseHandle(list);
            Self {
                threads,
                handles,
                user: GetGuiResources(me, GR_USEROBJECTS),
                gdi: GetGuiResources(me, GR_GDIOBJECTS),
                memory: memory.PrivateUsage,
            }
        }
    }
}

impl std::fmt::Display for Usage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            threads,
            handles,
            user,
            gdi,
            memory,
        } = self;
        let memory = *memory as f64 / 1_048_576.0;
        write!(
            f,
            "{threads} threads, {handles} handles, {user} USER, {gdi} GDI, {memory:.1} MiB"
        )
    }
}

/// Tempo de processador gasto por este programa.
fn work() -> Duration {
    let mut times = [FILETIME::default(); 4];
    let [born, dead, kernel, user] = &mut times;
    // SAFETY: a chamada só escreve os quatro tempos.
    unsafe { GetProcessTimes(GetCurrentProcess(), born, dead, kernel, user) }.expect("tempos");
    let sum: u64 = times[2..]
        .iter()
        .map(|time| u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime))
        .sum();
    Duration::from_nanos(sum * 100)
}

/// Abrir e fechar não deixa nada para trás.
#[test]
fn abrir_e_fechar_nao_deixa_nada() {
    let Some(_turn) = screen() else { return };
    let (item, area) = monitor();
    let canvas = Canvas::open("Ensaio das sobras", area);
    let edge = || super::capture::on_screen(area.x + 1, area.y + area.height as i32 / 2);
    let mut once = |n: u32| {
        canvas.show(n);
        let mut show = Show::of(item.clone());
        assert_eq!(show.next(), Shared::Chosen(Some(area)));
        show.sharing.begin();
        show.wait_for(n);
        let (watching, reel) = kkvm_media::Watching::new(|| {});
        System.watch(Format::H264, reel);
        drop(watching);
        show.closer = None;
    };
    // As primeiras carregam bibliotecas e criam as threads do sistema, que ficam.
    (1..=10).for_each(&mut once);
    let settle = || sleep(Duration::from_millis(1_500));
    settle();
    let (before, border) = (Usage::now(), edge());
    (11..=50).for_each(&mut once);
    settle();
    let after = Usage::now();
    report(format_args!("depois de 10 vezes: {before}"));
    report(format_args!("depois de 50 vezes: {after}"));
    assert_eq!(edge(), border, "sobrou a borda do sistema");
    assert!(after.threads <= before.threads + 2);
    assert!(after.handles <= before.handles + 20);
    assert!(after.user <= before.user && after.gdi <= before.gdi + 2);
    assert!(after.memory <= before.memory + (16 << 20));
}

/// O mesmo com o seletor, que é outro programa.
#[test]
fn abrir_e_fechar_o_seletor_nao_deixa_nada() {
    let Some(_turn) = screen() else { return };
    let canvas = Canvas::open(
        "Ensaio das sobras",
        Area {
            x: 60,
            y: 80,
            width: 640,
            height: 360,
        },
    );
    let once = |_| {
        canvas.come_forward();
        let mut show = Show::with(|outlet| System.share(Format::H264, outlet));
        eventually("seletor aberto", || !frames().is_empty());
        show.closer = None;
        assert!(frames().is_empty());
    };
    (0..5).for_each(once);
    sleep(Duration::from_millis(1_500));
    let before = Usage::now();
    (0..15).for_each(once);
    sleep(Duration::from_millis(1_500));
    let after = Usage::now();
    report(format_args!("seletor, depois de 5 vezes: {before}"));
    report(format_args!("seletor, depois de 20 vezes: {after}"));
    assert!(after.threads <= before.threads + 2);
    // Cada seletor é outro programa, e o Windows só recolhe a conversa com ele minutos depois.
    assert!(after.handles <= before.handles + 2 * 15 + 10);
    assert!(after.user <= before.user && after.gdi <= before.gdi + 2);
}

/// Codificador e decodificador, sem captura: cada parte, com a cena mudando a cada quadro.
#[test]
#[ignore = "medida"]
fn medir_o_video() {
    for (what, size, quality) in [
        ("1080p60", (1_920, 1_080), Quality::FULL),
        (
            "720p30",
            (1_280, 720),
            Quality {
                bitrate: 4_000_000,
                rate: 30,
                pixels: 1_280 * 720,
            },
        ),
    ] {
        let gpu = Gpu::open().expect("placa");
        let opening = Instant::now();
        drop(Converter::new(&gpu, plain(size)).expect("conversor"));
        let converter = opening.elapsed();
        let opening = Instant::now();
        let mut press = Press::new(size, quality);
        let opened = opening.elapsed();
        let mut decoder = Decoder::software().expect("decodificador");
        let pace = quality.interval();
        // Cenas prontas: o tempo de desenhá-las não é do produto.
        let screens: Vec<_> = (1..=16).map(|n| screenshot(&press.gpu, size, n)).collect();
        let (mut draw, mut code, mut open, mut bytes) = (vec![], vec![], vec![], 0);
        for n in 0..300_u32 {
            let started = Instant::now();
            let screen = &screens[n as usize % screens.len()];
            let (drawn, coded, frame) = press.timed(screen, n == 0);
            draw.push(drawn);
            code.push(coded);
            bytes += frame.len();
            let opening = Instant::now();
            let picture = decoder.open(&frame).expect("vivo").expect("abre na hora");
            open.push(opening.elapsed());
            assert_eq!((picture.width, picture.height), size);
            sleep(pace.saturating_sub(started.elapsed()));
        }
        let rate = bytes as f64 * 8.0 / (300.0 * pace.as_secs_f64()) / 1e6;
        report(format_args!(
            "{what}: {}; abrir {opened:.0?}, com {converter:.0?} do conversor; converter {}; comprimir {}; abrir o quadro {}; {rate:.1} Mb/s",
            press.encoder.name(),
            Times::new(draw),
            Times::new(code),
            Times::new(open)
        ));
    }
}

/// Da captura ao quadro, com uma janela que muda a cada imagem que o Windows monta.
#[test]
#[ignore = "medida"]
fn medir_o_compartilhamento() {
    let Some(_turn) = screen() else { return };
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let full = (1_920, 1_080);
    let small = Quality {
        bitrate: 4_000_000,
        rate: 30,
        pixels: 1_280 * 720,
    };
    for (what, (width, height), quality, fine) in [
        ("1080p60", full, Quality::FULL, false),
        ("1080p60 fino", full, Quality::FULL, true),
        ("720p30", full, small, false),
        ("720p30 fino", full, small, true),
        ("360p60", (640, 360), Quality::FULL, false),
        ("360p60 fino", (640, 360), Quality::FULL, true),
    ] {
        // SAFETY: só muda o relógio deste processo.
        unsafe {
            match fine {
                true => windows::Win32::Media::timeBeginPeriod(1),
                false => windows::Win32::Media::timeEndPeriod(1),
            }
        };
        let place = Area {
            x: 0,
            y: 0,
            width,
            height,
        };
        let canvas = Arc::new(Canvas::open("Medida", place));
        let mut show = Show::of(canvas.item());
        show.sharing.tune(quality);
        assert_eq!(show.next(), Shared::Chosen(None));
        show.sharing.begin();
        let moving = canvas.animate();
        for _ in 0..30 {
            let frame = show.frame();
            show.open(&frame);
        }
        let (started, cpu, painted) = (Instant::now(), work(), moving.shown());
        let (mut ages, mut opens, mut gaps, mut behind) = (vec![], vec![], vec![], 0);
        let mut last: Option<Instant> = None;
        while started.elapsed() < Duration::from_secs(8) {
            let frame = show.frame();
            let now = Instant::now();
            ages.push(now - frame.at);
            gaps.extend(last.replace(now).map(|last| now - last));
            let opening = Instant::now();
            let picture = show.open(&frame);
            opens.push(opening.elapsed());
            let size = (picture.width, picture.height);
            assert_eq!(size, fit(place.width, place.height, quality.pixels));
            if let Ok(seen) = number(&picture) {
                behind = behind.max(moving.shown() - seen);
            }
        }
        let time = started.elapsed().as_secs_f64();
        let cpu = (work() - cpu).as_secs_f64() / time;
        let count = ages.len();
        report(format_args!(
            "{what} da janela: {:.1} quadros/s de {:.1} imagens/s; da captura ao quadro {}; entre quadros {}; abrir {}; no máximo {behind} imagens atrás; processador {:.0}% de um núcleo ({cores} núcleos), com a janela e quem abre",
            count as f64 / time,
            f64::from(moving.shown() - painted) / time,
            Times::new(ages),
            Times::new(gaps),
            Times::new(opens),
            cpu * 100.0
        ));
    }
}
