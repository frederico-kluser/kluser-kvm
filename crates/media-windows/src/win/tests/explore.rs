//! Temporário: por que um seletor some sozinho.

use kkvm_media::{Area, Format, Studio};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetWindowThreadProcessId};
use windows::core::w;

use super::canvas::Canvas;
use super::share::{Show, wait};
use super::*;
use crate::win::System;
use crate::win::picker::frames;

const PLACE: Area = Area {
    x: 60,
    y: 80,
    width: 640,
    height: 360,
};

fn host(frame: HWND) -> u32 {
    let mut process = 0;
    // SAFETY: só pergunta.
    unsafe {
        if let Ok(inside) = FindWindowExW(Some(frame), None, w!("Windows.UI.Core.CoreWindow"), None)
        {
            GetWindowThreadProcessId(inside, Some(&mut process));
        }
    }
    process
}

fn open(canvas: &Canvas) -> Show {
    canvas.come_forward();
    let show = Show::with(|outlet| System.share(Format::H264, outlet));
    eventually("seletor aberto", || !frames().is_empty());
    show
}

fn watch(quick: u32, pause: u64) {
    let canvas = Canvas::open("Exploração", PLACE);
    for _ in 0..4 {
        for _ in 0..quick {
            open(&canvas).closer = None;
        }
        sleep(Duration::from_millis(pause));
        let mut show = open(&canvas);
        let since = Instant::now();
        let mut hosts = Vec::new();
        let mut gone = None;
        while since.elapsed() < Duration::from_millis(1_500) {
            let now = frames();
            if now.is_empty() {
                gone = Some(since.elapsed());
                break;
            }
            let host = host(now[0]);
            if hosts.last().is_none_or(|(_, last)| *last != host) {
                hosts.push((since.elapsed().as_millis(), host));
            }
            sleep(Duration::from_millis(2));
        }
        let end = wait(show.sharing.next(true), Duration::from_millis(50));
        report(format_args!(
            "some: {quick} rápidos, {pause} ms depois: sumiu em {gone:?}, fim {end:?}, processos {hosts:?}"
        ));
        show.closer = None;
        sleep(Duration::from_millis(300));
    }
}

#[test]
fn explora_1() {
    let Some(_turn) = screen() else { return };
    watch(0, 0);
    watch(1, 0);
    watch(1, 500);
}

#[test]
fn explora_2() {
    let Some(_turn) = screen() else { return };
    watch(5, 0);
    watch(5, 500);
    watch(5, 2_000);
}

#[test]
fn explora_3() {
    let Some(_turn) = screen() else { return };
    watch(20, 1_500);
}
