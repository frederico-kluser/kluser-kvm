//! Perguntas ao Windows. Temporário: não vai para o repositório.

use std::collections::BTreeMap;

use kkvm_media::Area;
use windows::Win32::System::Diagnostics::ProcessSnapshotting::*;
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_MINIMIZE, SW_SHOWNORMAL};
use windows::core::PCWSTR;

use super::canvas::Canvas;
use super::*;
use crate::win::capture::{Capture, News};
use crate::win::picker::frames;

const PLACE: Area = Area {
    x: 100,
    y: 100,
    width: 640,
    height: 360,
};

#[test]
fn explora_a_escondida() {
    let Some(_turn) = screen() else { return };
    let gpu = Gpu::open().expect("placa");
    let canvas = Canvas::open("Exploração", PLACE);
    canvas.show(1);
    let item = canvas.item();
    let capture = Capture::open(&gpu, &item, (640, 360), false).expect("captura");
    let mut look = |what: &str| {
        let until = Instant::now() + Duration::from_millis(700);
        let mut seen = Vec::new();
        while let Ok(news) = capture.next(until) {
            match news {
                News::Shot(shot) => seen.push((shot.size, shot.content)),
                _ => break,
            }
        }
        report(format_args!(
            "{what}: imagens {seen:?}, tamanho {:?}, nome {:?}",
            item.Size().map(|s| (s.Width, s.Height)),
            item.DisplayName().map(|n| n.to_string_lossy())
        ));
    };
    look("aberta");
    canvas.change(SW_MINIMIZE);
    look("minimizada");
    canvas.show(2);
    look("minimizada e pintada");
    canvas.change(SW_SHOWNORMAL);
    look("de volta");
    canvas.change(SW_HIDE);
    look("escondida");
    canvas.change(SW_SHOWNORMAL);
    look("de volta");
    canvas.show(3);
    look("pintada");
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
