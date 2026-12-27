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
use super::codec::{Press, decoders};
use super::share::Show;
use super::*;
use crate::win::System;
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
    let once = |n: u32| {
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
    eventually("cena na tela", || edge()[0] == edge()[1]);
    let plain = edge();
    // As primeiras carregam bibliotecas e criam as threads do sistema, que ficam.
    let seen: Vec<Usage> = (0..5)
        .map(|round| {
            (1..=10).for_each(|n| once(round * 10 + n));
            sleep(Duration::from_millis(1_500));
            let now = Usage::now();
            report(format_args!("depois de {} vezes: {now}", (round + 1) * 10));
            now
        })
        .collect();
    canvas.show(0);
    eventually("borda do sistema fora", || edge() == plain);
    let (before, after) = (seen[0], seen[4]);
    assert!(after.threads <= before.threads + 2);
    assert!(after.handles <= before.handles + 20);
    assert!(after.user <= before.user && after.gdi <= before.gdi + 2);
    // A placa em software devolve a memória quando quer: só um aumento que não para é uma sobra.
    let mut pairs = seen[..2]
        .iter()
        .flat_map(|early| seen[3..].iter().map(move |late| (early, late)));
    assert!(pairs.any(|(early, late)| late.memory < early.memory + (16 << 20)));
}

/// Consultar os formatos antes de cada sessão não deve consumir um recurso por consulta.
#[test]
fn abrir_e_fechar_o_seletor_consulta_dos_formatos() {
    let Some(_turn) = screen() else { return };
    let check = |_| assert_eq!(System.encodes(), [Format::H264]);
    (0..5).for_each(check);
    sleep(Duration::from_millis(500));
    let before = Usage::now();
    (0..50).for_each(check);
    sleep(Duration::from_millis(500));
    let after = Usage::now();
    report(format_args!("consulta, depois de 5 vezes: {before}"));
    report(format_args!("consulta, depois de 55 vezes: {after}"));
    assert!(after.handles <= before.handles + 5);
}

/// Verificar separadamente a criação e a solicitação de uma escolha.
#[test]
fn abrir_e_fechar_o_seletor_na_mesma_janela() {
    use crate::win::picker::Owner;
    let Some(_turn) = screen() else { return };
    let _apartment = crate::win::library::Apartment::enter().unwrap();
    let canvas = Canvas::open(
        "Ensaio das sobras",
        Area {
            x: 60,
            y: 80,
            width: 640,
            height: 360,
        },
    );
    for _ in 0..5 {
        drop(Owner::new().unwrap());
    }
    let first = Usage::now();
    for _ in 0..20 {
        drop(Owner::new().unwrap());
    }
    let last = Usage::now();
    report(format_args!(
        "dona e seletor sem pedido, handles depois de 5 e 25: {} e {}",
        first.handles, last.handles
    ));
    let owner = Owner::new().unwrap();
    let once = |_| {
        canvas.come_forward();
        let close = spawn(|| {
            eventually("seletor aberto", || !frames().is_empty());
            for window in frames() {
                // SAFETY: só põe a mensagem de fechar.
                unsafe {
                    use windows::Win32::Foundation::{LPARAM, WPARAM};
                    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
                    PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap();
                }
            }
        });
        let answer = owner.ask(&crate::win::share::Line::default());
        assert!(matches!(answer, Err(kkvm_media::End::Cancelled)));
        close.join().unwrap();
        eventually("seletor fechado", || frames().is_empty());
    };
    (0..5).for_each(once);
    sleep(Duration::from_millis(1500));
    let before = Usage::now();
    (0..20).for_each(once);
    sleep(Duration::from_millis(1500));
    let after = Usage::now();
    report(format_args!(
        "mesma dona, handles depois de 5 e 25: {} e {}",
        before.handles, after.handles
    ));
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
    let midway = Usage::now();
    (0..20).for_each(once);
    sleep(Duration::from_millis(1_500));
    let after = Usage::now();
    report(format_args!("seletor, depois de 5 vezes: {before}"));
    report(format_args!("seletor, depois de 20 vezes: {midway}"));
    report(format_args!("seletor, depois de 40 vezes: {after}"));
    assert!(after.threads <= before.threads + 2);
    assert!(after.handles <= before.handles + 20);
    assert!(after.user <= before.user && after.gdi <= before.gdi + 2);
}

/// Uma tela em que tudo se move e nada é liso: metade é um degradê, e metade, blocos sem relação entre si.
fn busy(gpu: &Gpu, (width, height): Size, number: u32) -> ID3D11Texture2D {
    let pixels = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
    let bytes: Vec<u8> = pixels
        .flat_map(|(x, y)| {
            let block =
                ((x + number * 4) / 8).wrapping_mul(73_856_093) ^ (y / 8).wrapping_mul(19_349_663);
            let light = match y < height / 2 {
                true => x + number * 3,
                false => block >> 7,
            };
            [
                light as u8,
                (x / 2 + number) as u8,
                (y / 2 + number) as u8,
                255,
            ]
        })
        .collect();
    let format = DXGI_FORMAT_B8G8R8A8_UNORM;
    let data = Some((&bytes[..], width * 4));
    gpu.texture((width, height), format, D3D11_BIND_SHADER_RESOURCE, data)
        .expect("textura")
}

const SMALL: Quality = Quality {
    bitrate: 4_000_000,
    rate: 30,
    pixels: 1_280 * 720,
};

/// Codificador e decodificador, sem captura: cada parte, com a imagem mudando a cada quadro.
#[test]
#[ignore = "medida"]
fn medir_o_video() {
    type Draw = fn(&Gpu, Size, u32) -> ID3D11Texture2D;
    for (what, size, quality, picture) in [
        (
            "1080p60, cena",
            (1_920, 1_080),
            Quality::FULL,
            screenshot as Draw,
        ),
        ("1080p60, tudo se move", (1_920, 1_080), Quality::FULL, busy),
        ("720p30, cena", (1_280, 720), SMALL, screenshot),
        ("720p30, tudo se move", (1_280, 720), SMALL, busy),
    ] {
        let mut press = Press::new(size, quality);
        let mut decoders = decoders();
        let pace = quality.interval();
        // Prontas antes: o tempo de desenhá-las não é do produto.
        let screens: Vec<_> = (1..=16).map(|n| picture(&press.gpu, size, n)).collect();
        // O primeiro quadro abre também o codificador.
        let opening = Instant::now();
        press.timed(&screens[0], true);
        let opened = opening.elapsed();
        let (mut draw, mut code, mut bytes) = (vec![], vec![], 0);
        let mut opens = vec![vec![]; decoders.len()];
        let start = Instant::now();
        for n in 0..300_u32 {
            let started = Instant::now();
            let (drawn, coded, frame) = press.timed(&screens[n as usize % screens.len()], n == 0);
            draw.push(drawn);
            code.push(coded);
            bytes += frame.len();
            for (decoder, times) in decoders.iter_mut().zip(&mut opens) {
                let opening = Instant::now();
                let picture = decoder.open(&frame).expect("vivo").expect("abre na hora");
                times.push(opening.elapsed());
                assert_eq!((picture.width, picture.height), size);
            }
            sleep(pace.saturating_sub(started.elapsed()));
        }
        let time = start.elapsed().as_secs_f64();
        report(format_args!(
            "{what}: {}; primeiro quadro em {opened:.0?}; converter {}; comprimir {}; {:.1} quadros/s, {:.1} Mb/s",
            press.name(),
            Times::new(draw),
            Times::new(code),
            300.0 / time,
            bytes as f64 * 8.0 / time / 1e6,
        ));
        for (decoder, times) in decoders.iter().zip(opens) {
            report(format_args!(
                "{what}: abrir, na placa {}: {}",
                decoder.is_hardware(),
                Times::new(times)
            ));
        }
    }
}

/// Da captura ao quadro, com uma janela que muda a cada imagem que o Windows monta.
#[test]
#[ignore = "medida"]
fn medir_o_compartilhamento() {
    let Some(_turn) = screen() else { return };
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let full = (1_920, 1_080);
    for (what, (width, height), quality) in [
        ("1080p60", full, Quality::FULL),
        ("720p30", full, SMALL),
        ("360p60", (640, 360), Quality::FULL),
    ] {
        let place = Area {
            x: 0,
            y: 0,
            width,
            height,
        };
        let canvas = Arc::new(Canvas::open("Medida", place));
        canvas.paint_beyond_screen();
        let mut show = Show::of(canvas.item());
        show.sharing.tune(quality);
        assert_eq!(show.next(), Shared::Chosen(None));
        let opening = Instant::now();
        show.sharing.begin();
        let frame = show.frame();
        let first = opening.elapsed();
        show.open(&frame);
        let moving = canvas.animate();
        for _ in 0..30 {
            let frame = show.frame();
            show.open(&frame);
        }
        let (started, cpu, painted) = (Instant::now(), work(), moving.shown());
        let (mut ages, mut opens, mut gaps) = (vec![], vec![], vec![]);
        let (mut behind, mut torn) = (0, 0);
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
            match number(&picture) {
                Ok(seen) => behind = behind.max(moving.shown() - seen),
                Err(_) => torn += 1,
            }
        }
        let time = started.elapsed().as_secs_f64();
        let cpu = (work() - cpu).as_secs_f64() / time;
        let count = ages.len();
        report(format_args!(
            "{what}: primeiro quadro em {first:.0?}; {:.1} quadros/s de {:.1} imagens/s; da captura ao quadro {}; entre quadros {}; abrir {}; no máximo {behind} imagens atrás, e {torn} pintadas pela metade; processador {:.0}% de um núcleo ({cores} núcleos), com a janela e quem abre",
            count as f64 / time,
            f64::from(moving.shown() - painted) / time,
            Times::new(ages),
            Times::new(gaps),
            Times::new(opens),
            cpu * 100.0
        ));
    }
}
