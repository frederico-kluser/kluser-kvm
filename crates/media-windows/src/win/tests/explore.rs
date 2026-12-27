//! Perguntas ao Windows. Temporário: não vai para o repositório.

use std::collections::BTreeMap;

use kkvm_media::Area;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::GraphicsCaptureItem;
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D11::D3D11_CREATE_DEVICE_BGRA_SUPPORT;
use windows::Win32::Graphics::Direct3D11on12::D3D11On12CreateDevice;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_QUEUE_DESC, D3D12CreateDevice, ID3D12CommandQueue, ID3D12Device5,
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory4};
use windows::Win32::System::Diagnostics::ProcessSnapshotting::*;
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW};
use windows::core::{IInspectable, Interface, PCWSTR};

use super::canvas::Canvas;
use super::picker::{Kind, Picker};
use super::*;
use crate::win::capture::{Capture, News};
use crate::win::picker::frames;
use crate::win::share::Line;

const PLACE: Area = Area {
    x: 100,
    y: 100,
    width: 640,
    height: 360,
};

/// Fecha a janela e conta quando o item percebe, sem ninguém por perto ou com alguém.
fn closes(what: &str, item: GraphicsCaptureItem, canvas: Canvas, how: How) {
    let gpu = Gpu::open().expect("placa");
    let capture = how
        .captures
        .then(|| Capture::open(&gpu, &item, (640, 360), false).expect("captura"));
    if let Some(capture) = &capture {
        let _ = capture.next(Instant::now() + Duration::from_secs(3));
    }
    let told: Arc<Mutex<Option<Instant>>> = Arc::default();
    if how.listens {
        let to = Arc::clone(&told);
        item.Closed(
            &TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
                *to.lock().expect("hora") = Some(Instant::now());
                Ok(())
            }),
        )
        .expect("assinar");
    }
    let closing = Instant::now();
    drop(canvas);
    let (mut size, mut name) = (None, None);
    while closing.elapsed() < Duration::from_millis(2_500) {
        if how.pumps {
            let mut message = MSG::default();
            // SAFETY: a fila é desta thread.
            unsafe {
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
            }
        }
        if size.is_none() && item.Size().is_ok_and(|size| size.Width == 0) {
            size = Some(closing.elapsed());
        }
        if name.is_none() && item.DisplayName().is_ok_and(|name| name.is_empty()) {
            name = Some(closing.elapsed());
        }
        sleep(Duration::from_millis(5));
    }
    let told = told.lock().expect("hora").map(|at| at - closing);
    let session = Capture::open(&gpu, &item, (640, 360), false).map(|_| ());
    report(format_args!(
        "fim: {what}: tamanho em {size:?}, nome em {name:?}, aviso em {told:?}; outra captura {session:?}"
    ));
}

#[derive(Clone, Copy)]
struct How {
    captures: bool,
    listens: bool,
    pumps: bool,
}

/// Escolhe a janela no seletor de verdade.
fn picked(canvas: &Canvas) -> GraphicsCaptureItem {
    canvas.come_forward();
    let (tell, item) = std::sync::mpsc::channel();
    spawn(move || {
        let _ = tell.send(crate::win::picker::pick(&Line::default()));
    });
    Picker::appears().choose(Kind::Window, "Exploração");
    item.recv().expect("resposta").expect("janela")
}

#[test]
fn explora_o_fim_da_escolhida() {
    let Some(_turn) = screen() else { return };
    for (what, listens, pumps) in [
        ("escolhida", false, false),
        ("escolhida com inscrição", true, false),
        ("escolhida com inscrição e mensagens", true, true),
    ] {
        let canvas = Canvas::open("Exploração", PLACE);
        let item = picked(&canvas);
        let how = How {
            captures: true,
            listens,
            pumps,
        };
        spawn(move || closes(what, item, canvas, how))
            .join()
            .expect("caso");
    }
}

/// Uma placa que se pode arrancar: Direct3D 11 por cima do 12, que tem uma chamada para isso.
fn fragile() -> windows::core::Result<(Gpu, ID3D12Device5)> {
    // SAFETY: só cria objetos, com valores que vivem até o fim das chamadas.
    unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory1()?;
        let warp: IDXGIAdapter = factory.EnumWarpAdapter()?;
        let mut twelve: Option<ID3D12Device5> = None;
        D3D12CreateDevice(&warp, D3D_FEATURE_LEVEL_11_0, &mut twelve)?;
        let twelve = twelve.expect("placa");
        let about = D3D12_COMMAND_QUEUE_DESC::default();
        let queue: ID3D12CommandQueue = twelve.CreateCommandQueue(&about)?;
        let (mut device, mut context) = (None, None);
        D3D11On12CreateDevice(
            &twelve,
            D3D11_CREATE_DEVICE_BGRA_SUPPORT.0 as u32,
            None,
            Some(&[Some(queue.cast()?)]),
            0,
            Some(&mut device),
            Some(&mut context),
            None,
        )?;
        let gpu = Gpu::with(device.expect("placa"), context.expect("placa"))?;
        Ok((gpu, twelve))
    }
}

#[test]
fn explora_a_placa_perdida() {
    use super::share::Show;
    use kkvm_media::Shared;
    let Some(_turn) = screen() else { return };
    let canvas = Canvas::open("Exploração", PLACE);
    canvas.show(1);
    let (gpu, twelve) = match fragile() {
        Ok(both) => both,
        Err(e) => return report(format_args!("perdida: não abre: {e}")),
    };
    report(format_args!("perdida: software {}", gpu.is_software));
    let capture = Capture::open(&gpu, &canvas.item(), (640, 360), false);
    let capture = match capture {
        Ok(capture) => capture,
        Err(e) => return report(format_args!("perdida: não captura: {e}")),
    };
    match capture.next(Instant::now() + Duration::from_secs(3)) {
        Ok(News::Shot(shot)) => {
            let drawn = Converter::new(&gpu, plain((640, 360))).and_then(|mut converter| {
                converter.draw(&gpu, &shot.texture)?;
                Ok(number(&seen(&gpu, converter.image())))
            });
            report(format_args!("perdida: antes {drawn:?}"));
        }
        Ok(News::Nothing) => return report(format_args!("perdida: nada em 3 s")),
        Ok(News::Closed) => return report(format_args!("perdida: fechada")),
        Err(e) => return report(format_args!("perdida: erro {e}")),
    }
    drop(capture);
    let item = canvas.item();
    let mut show = Show::with(|outlet| {
        crate::win::start(outlet, move |outlet, line| {
            crate::win::share::present(item, || Ok(gpu), outlet, line)
        })
    });
    report(format_args!("perdida: {:?}", show.next()));
    show.sharing.begin();
    show.wait_for(1);
    let lost = Instant::now();
    // SAFETY: arranca a placa deste ensaio.
    unsafe { twelve.RemoveDevice() };
    let end = show.after_frames();
    report(format_args!("perdida: {end:?} em {:?}", lost.elapsed()));
    let _ = Shared::Chosen(None);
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
    *BEFORE.lock().expect("antes") = before.clone();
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

static BEFORE: Mutex<BTreeMap<(String, String), usize>> = Mutex::new(BTreeMap::new());

/// Roda no fim, com outros ensaios no meio: diz se o que sobrou some sozinho.
#[test]
fn zz_explora_as_sobras_depois() {
    let before = BEFORE.lock().expect("antes").clone();
    for wait in 0..5 {
        let after = handles();
        let ports = |all: &BTreeMap<(String, String), usize>| {
            all.iter()
                .filter(|((kind, _), _)| kind.starts_with("ALPC"))
                .map(|(_, count)| count)
                .sum::<usize>()
        };
        report(format_args!(
            "portas: antes {}, {} s depois {}; no total {}",
            ports(&before),
            wait * 30,
            ports(&after),
            after.values().sum::<usize>()
        ));
        sleep(Duration::from_secs(30));
    }
}
