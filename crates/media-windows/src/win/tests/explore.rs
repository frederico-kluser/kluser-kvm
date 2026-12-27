//! Perguntas ao Windows. Temporário: não vai para o repositório.

use std::collections::BTreeMap;

use kkvm_media::{Area, Quality};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::System::DispatcherQueueController;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::Diagnostics::ProcessSnapshotting::*;
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT,
    DQTYPE_THREAD_DEDICATED, DispatcherQueueOptions,
};
use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW};
use windows::core::{IInspectable, Interface, PCWSTR, Ref};

use super::canvas::{Canvas, monitor};
use super::*;
use crate::win::capture::{Capture, News};
use crate::win::encoder::Encoder;
use crate::win::library::Apartment;
use crate::win::picker::frames;

const PLACE: Area = Area {
    x: 100,
    y: 100,
    width: 640,
    height: 360,
};

fn clock() -> i64 {
    use windows::Win32::System::Performance::*;
    let (mut count, mut second) = (0, 0);
    // SAFETY: só lê o relógio.
    unsafe {
        let _ = QueryPerformanceCounter(&mut count);
        let _ = QueryPerformanceFrequency(&mut second);
    }
    (i128::from(count) * 10_000_000 / i128::from(second)) as i64
}

type Seen = Arc<Mutex<Vec<(i64, i64, (i32, i32), Size)>>>;

fn print(what: &str, since: i64, seen: &Seen) {
    let all = std::mem::take(&mut *seen.lock().expect("lista"));
    report(format_args!("{what}: {} imagens", all.len()));
    for (arrived, at, content, texture) in all.iter().take(6) {
        report(format_args!(
            "{what}: chegou {:.1} ms depois, de {:.1} ms, conteúdo {content:?}, textura {texture:?}",
            (arrived - since) as f64 / 1e4,
            (at - since) as f64 / 1e4
        ));
    }
}

#[test]
fn explora_recriar() {
    let Some(_turn) = screen() else { return };
    let gpu = Gpu::open().expect("placa");
    let canvas = Canvas::open("Exploração", PLACE);
    canvas.show(1);
    let dxgi: IDXGIDevice = gpu.device.cast().expect("dxgi");
    // SAFETY: placa viva.
    let device: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
        .and_then(|d| d.cast())
        .expect("device");
    for (what, item, size) in [
        ("janela", canvas.item(), (640, 360)),
        ("monitor", monitor().0, (1024, 768)),
    ] {
        let whole = |(w, h): (i32, i32)| SizeInt32 {
            Width: w,
            Height: h,
        };
        let format = DirectXPixelFormat::B8G8R8A8UIntNormalized;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&device, format, 3, whole(size))
            .expect("pool");
        let seen = Seen::default();
        let to = Arc::clone(&seen);
        pool.FrameArrived(
            &TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(
                move |pool: Ref<Direct3D11CaptureFramePool>, _| {
                    while let Some(frame) = pool.as_ref().and_then(|p| p.TryGetNextFrame().ok()) {
                        let at = frame.SystemRelativeTime()?.duration;
                        let content = frame.ContentSize()?;
                        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
                        // SAFETY: é uma textura.
                        let texture: ID3D11Texture2D = unsafe { access.GetInterface() }?;
                        to.lock().expect("lista").push((
                            clock(),
                            at,
                            (content.Width, content.Height),
                            extent(&texture),
                        ));
                    }
                    Ok(())
                },
            ),
        )
        .expect("evento");
        let session = pool.CreateCaptureSession(&item).expect("sessão");
        let started = clock();
        session.StartCapture().expect("início");
        sleep(Duration::from_millis(700));
        print(&format!("{what} abriu"), started, &seen);
        for size in [size, (800, 450), size, (400, 300)] {
            let started = clock();
            pool.Recreate(&device, format, 3, whole(size))
                .expect("recriar");
            sleep(Duration::from_millis(700));
            print(
                &format!("{what} parada, recriada em {size:?}"),
                started,
                &seen,
            );
        }
        if what == "janela" {
            for size in [(800, 450), (400, 300), (1280, 720), (640, 360)] {
                let started = clock();
                canvas.place(Area {
                    width: size.0 as u32,
                    height: size.1 as u32,
                    ..PLACE
                });
                sleep(Duration::from_millis(500));
                print(&format!("{what} esticada para {size:?}"), started, &seen);
                report(format_args!("item agora: {:?}", item.Size()));
                let started = clock();
                pool.Recreate(&device, format, 3, whole(size))
                    .expect("recriar");
                sleep(Duration::from_millis(500));
                print(
                    &format!("{what} esticada, recriada em {size:?}"),
                    started,
                    &seen,
                );
                let started = clock();
                canvas.show(size.0 as u32);
                sleep(Duration::from_millis(300));
                print(&format!("{what} esticada, pintada"), started, &seen);
            }
        }
        // Outra sessão no mesmo item, com a primeira ainda aberta.
        let pool2 = Direct3D11CaptureFramePool::CreateFreeThreaded(&device, format, 3, whole(size))
            .expect("pool");
        let session2 = pool2.CreateCaptureSession(&item).expect("sessão");
        let started = clock();
        session2.StartCapture().expect("início");
        let first = loop {
            if let Ok(frame) = pool2.TryGetNextFrame() {
                break frame;
            }
            sleep(Duration::from_millis(1));
        };
        report(format_args!(
            "{what}: outra sessão dá a primeira em {:.1} ms, de {:.1} ms",
            (clock() - started) as f64 / 1e4,
            (first.SystemRelativeTime().expect("hora").duration - started) as f64 / 1e4
        ));
        let _ = (
            session2.Close(),
            pool2.Close(),
            session.Close(),
            pool.Close(),
        );
    }
}

fn queue(
    kind: windows::Win32::System::WinRT::DISPATCHERQUEUE_THREAD_TYPE,
) -> DispatcherQueueController {
    // SAFETY: só cria a fila.
    unsafe {
        CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: kind,
            apartmentType: DQTAT_COM_NONE,
        })
    }
    .expect("fila")
}

/// Fecha a janela e conta quem ficou sabendo.
fn closes(what: &str, item: GraphicsCaptureItem, canvas: Canvas, pump: bool) {
    let gpu = Gpu::open().expect("placa");
    let capture = Capture::open(&gpu, &item, (640, 360), false).expect("captura");
    let first = capture.next(Instant::now() + Duration::from_secs(3));
    report(format_args!(
        "{what}: primeira {}",
        matches!(first, Ok(News::Shot(_)))
    ));
    let told: Arc<Mutex<Option<Instant>>> = Arc::default();
    let to = Arc::clone(&told);
    item.Closed(
        &TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
            *to.lock().expect("hora") = Some(Instant::now());
            Ok(())
        }),
    )
    .expect("assinar");
    let closing = Instant::now();
    let closer = spawn(move || drop(canvas));
    let mut next = 0;
    while closing.elapsed() < Duration::from_millis(1_500) && told.lock().expect("hora").is_none() {
        if pump {
            let mut message = MSG::default();
            // SAFETY: a fila é desta thread.
            unsafe {
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
            }
        }
        if closing.elapsed().as_millis() >= next {
            next += 300;
            report(format_args!(
                "{what}: {:?}: tamanho {:?}, nome {:?}",
                closing.elapsed(),
                item.Size().map(|s| (s.Width, s.Height)),
                item.DisplayName().map(|n| n.to_string_lossy())
            ));
        }
        sleep(Duration::from_millis(1));
    }
    closer.join().expect("fechar");
    let told = told.lock().expect("hora").map(|at| at - closing);
    let news = match capture.next(Instant::now() + Duration::from_millis(50)) {
        Ok(News::Shot(_)) => "imagem",
        Ok(News::Nothing) => "nada",
        Ok(News::Gone) => "sumiu",
        Ok(News::Closed) => "fechada",
        Err(_) => "erro",
    };
    report(format_args!(
        "{what}: aviso {told:?}; a captura diz {news}; tamanho {:?}, nome {:?}",
        item.Size().map(|s| (s.Width, s.Height)),
        item.DisplayName().map(|n| n.to_string_lossy())
    ));
}

#[test]
fn explora_o_fim() {
    let Some(_turn) = screen() else { return };
    let open = || Canvas::open("Exploração", PLACE);
    spawn(move || {
        let canvas = open();
        closes("sem fila", canvas.item(), canvas, false);
    })
    .join()
    .expect("caso");
    spawn(move || {
        let _queue = queue(DQTYPE_THREAD_CURRENT);
        let canvas = open();
        closes(
            "com DispatcherQueue e mensagens",
            canvas.item(),
            canvas,
            true,
        );
    })
    .join()
    .expect("caso");
    spawn(move || {
        let _com = Apartment::enter().expect("STA");
        let canvas = open();
        closes("STA com mensagens", canvas.item(), canvas, true);
    })
    .join()
    .expect("caso");
    spawn(move || {
        let canvas = open();
        closes("MTA com mensagens", canvas.item(), canvas, true);
    })
    .join()
    .expect("caso");
    spawn(move || {
        let canvas = open();
        let item = canvas.item();
        let _queue = queue(DQTYPE_THREAD_CURRENT);
        closes("fila só depois do item", item, canvas, true);
    })
    .join()
    .expect("caso");
    spawn(move || {
        // O item nasce em uma thread com fila própria, e quem captura não atende mensagens.
        let controller = queue(DQTYPE_THREAD_DEDICATED);
        let canvas = open();
        let window = canvas.window().0 as isize;
        let (tell, item) = std::sync::mpsc::channel();
        controller
            .DispatcherQueue()
            .expect("fila")
            .TryEnqueue(&windows::System::DispatcherQueueHandler::new(move || {
                use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
                let interop =
                    windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
                // SAFETY: a janela está viva.
                let item: GraphicsCaptureItem = unsafe {
                    interop.CreateForWindow(windows::Win32::Foundation::HWND(window as *mut _))
                }?;
                let _ = tell.send(item);
                Ok(())
            }))
            .expect("pedido");
        let item = item.recv().expect("item");
        closes("item de uma fila dedicada", item, canvas, false);
    })
    .join()
    .expect("caso");
}

#[test]
fn explora_os_tamanhos() {
    let gpu = Gpu::open().expect("placa");
    let sides = [
        16, 18, 24, 30, 32, 34, 38, 46, 48, 50, 62, 64, 66, 80, 96, 98, 100, 112, 128, 130, 160,
        176,
    ];
    let mut sizes: Vec<Size> = Vec::new();
    for side in sides {
        sizes.extend([
            (side, side),
            (side, 1080),
            (1920, side),
            (side, 2160),
            (4096, side),
        ]);
    }
    sizes.extend([
        (1080, 1920),
        (2714, 762),
        (3324, 622),
        (3840, 540),
        (4096, 506),
        (4098, 504),
        (4600, 450),
        (5000, 414),
        (7680, 270),
        (1440, 1440),
        (762, 2714),
        (540, 3840),
        (480, 4320),
    ]);
    let mut bad = Vec::new();
    for size in sizes {
        match Encoder::open(&gpu, size, Quality::FULL).and_then(|mut e| e.prove(&gpu)) {
            Ok(_) => {}
            Err(e) => bad.push(format!("{size:?} {:08x}", e.code().0)),
        }
    }
    for part in bad.chunks(6) {
        report(format_args!("tamanhos recusados: {}", part.join("; ")));
    }
}

fn handles() -> BTreeMap<(String, String), usize> {
    let mut all = BTreeMap::new();
    // SAFETY: a fotografia é deste processo, e é lida e solta aqui.
    unsafe {
        let mut shot = HPSS::default();
        let what = PSS_CAPTURE_HANDLES
            | PSS_CAPTURE_HANDLE_BASIC_INFORMATION
            | PSS_CAPTURE_HANDLE_NAME_INFORMATION;
        assert_eq!(
            PssCaptureSnapshot(GetCurrentProcess(), what, None, &mut shot),
            0
        );
        let mut mark = HPSSWALK::default();
        PssWalkMarkerCreate(None, &mut mark);
        loop {
            let mut entry = PSS_HANDLE_ENTRY::default();
            let raw = std::slice::from_raw_parts_mut(
                (&raw mut entry).cast::<u8>(),
                size_of::<PSS_HANDLE_ENTRY>(),
            );
            if PssWalkSnapshot(shot, PSS_WALK_HANDLES, mark, Some(raw)) != 0 {
                break;
            }
            let text = |name: PCWSTR, length: u16| match name.is_null() {
                true => String::new(),
                false => String::from_utf16_lossy(std::slice::from_raw_parts(
                    name.0,
                    usize::from(length) / 2,
                )),
            };
            let kind = text(entry.TypeName, entry.TypeNameLength);
            let name = text(entry.ObjectName, entry.ObjectNameLength);
            *all.entry((kind, name)).or_insert(0) += 1;
        }
        PssWalkMarkerFree(mark);
        PssFreeSnapshot(GetCurrentProcess(), shot);
    }
    all
}

#[test]
fn explora_as_sobras_do_seletor() {
    use super::share::Show;
    use crate::win::System;
    use kkvm_media::{Format, Studio};
    let Some(_turn) = screen() else { return };
    let canvas = Canvas::open("Exploração", PLACE);
    let once = |n: u32| {
        canvas.come_forward();
        let mut show = Show::with(|outlet| System.share(Format::H264, outlet));
        eventually("seletor aberto", || !frames().is_empty());
        if n.is_multiple_of(2) {
            sleep(Duration::from_millis(300));
        }
        show.closer = None;
    };
    (0..5).for_each(once);
    sleep(Duration::from_millis(1_500));
    let before = handles();
    for round in 0..3 {
        (0..10).for_each(once);
        sleep(Duration::from_millis(1_500));
        let after = handles();
        let total = |all: &BTreeMap<_, usize>| all.values().sum::<usize>();
        report(format_args!(
            "sobras {round}: {} handles viraram {}",
            total(&before),
            total(&after)
        ));
        for ((kind, name), count) in &after {
            let old = before
                .get(&(kind.clone(), name.clone()))
                .copied()
                .unwrap_or(0);
            if *count > old {
                report(format_args!(
                    "sobras {round}: {kind} {name:?}: {old} -> {count}"
                ));
            }
        }
    }
}

/// O fim da janela que veio do seletor.
#[test]
fn explora_o_fim_da_escolhida() {
    let Some(_turn) = screen() else { return };
    let canvas = Canvas::open("Ensaio do seletor", PLACE);
    canvas.show(9);
    canvas.come_forward();
    let mut show = super::picker::share();
    super::picker::Picker::appears().choose(super::picker::Kind::Window, "Ensaio do seletor");
    report(format_args!("escolhida: {:?}", show.next()));
    show.sharing.begin();
    show.wait_for(9);
    let closing = Instant::now();
    drop(canvas);
    let mut frames = 0;
    while closing.elapsed() < Duration::from_secs(4) {
        match super::share::wait(show.sharing.next(true), Duration::from_millis(500)) {
            Some(kkvm_media::Shared::Frame(_)) => frames += 1,
            Some(other) => {
                report(format_args!(
                    "escolhida e fechada: {other:?} em {:?}",
                    closing.elapsed()
                ));
                break;
            }
            None => {}
        }
    }
    report(format_args!("escolhida e fechada: {frames} quadros depois"));
}
