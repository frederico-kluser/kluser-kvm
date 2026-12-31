//! A captura real sem seletor nestes ensaios só roda em computadores descartáveis do CI.

use std::sync::mpsc::channel;

use block2::RcBlock;
use kkvm_media::{End, Format, Picture, Quality, Shared, Sharing, Studio};
use objc2::AnyThread;
use objc2::rc::{Retained, Weak, autoreleasepool};
use objc2_core_foundation::CGPoint;
use objc2_core_graphics::{CGDisplayBounds, CGMainDisplayID, CGWarpMouseCursorPosition};
use objc2_foundation::{NSArray, NSError};
use objc2_screen_capture_kit::{SCContentFilter, SCDisplay, SCShareableContent};

use super::super::Mac;
use super::super::share::Listener;
use crate::comum::{LONG, Viewer, until, wait};
use crate::place::Place;

fn is_disposable() -> bool {
    let disposable = std::env::var("RUNNER_ENVIRONMENT").is_ok_and(|v| v == "github-hosted");
    if !disposable {
        println!("pulado: só captura sem seletor em um computador descartável");
    }
    disposable
}

/// O monitor principal, como se alguém o tivesse escolhido.
fn main_display() -> Retained<SCContentFilter> {
    let (tell, found) = channel();
    let done = RcBlock::new(move |content: *mut SCShareableContent, _: *mut NSError| {
        // SAFETY: a lista, quando existe, vale durante esta chamada.
        let displays = unsafe { content.as_ref().map(|content| content.displays()) };
        // SAFETY: o monitor é válido.
        let is_main =
            |display: &Retained<SCDisplay>| unsafe { display.displayID() } == CGMainDisplayID();
        let main = displays.and_then(|all| all.to_vec().into_iter().find(is_main));
        let _ = tell.send(main);
    });
    // SAFETY: o bloco pode rodar em outra thread, e só leva o que pode ir com ele.
    unsafe { SCShareableContent::getShareableContentWithCompletionHandler(&done) };
    let main = found.recv_timeout(LONG).expect("lista de monitores");
    let main = main.expect("monitor principal, com permissão de gravar a tela");
    // SAFETY: o monitor e a lista vazia são válidos.
    unsafe {
        let none = NSArray::new();
        SCContentFilter::initWithDisplay_excludingWindows(SCContentFilter::alloc(), &main, &none)
    }
}

struct Direct {
    listener: Retained<Listener>,
    sharing: Sharing,
    viewer: Viewer,
    place: Place,
}

impl Direct {
    /// Captura o monitor principal, e diz que quem assiste já sabe onde ele está.
    fn start() -> Self {
        let (sharing, outlet) = Sharing::new();
        let listener = Listener::new(outlet);
        let filter = main_display();
        listener.begin(&filter);
        let bounds = CGDisplayBounds(CGMainDisplayID());
        let place = Place {
            x: bounds.origin.x,
            y: bounds.origin.y,
            width: bounds.size.width,
            height: bounds.size.height,
            // SAFETY: o filtro é válido.
            scale: unsafe { filter.pointPixelScale() }.into(),
        };
        let direct = Self {
            listener,
            sharing,
            viewer: Viewer::new(&Mac),
            place,
        };
        let chosen = wait(LONG, direct.sharing.next(true));
        assert_eq!(chosen, Shared::Chosen(Some(place.area())));
        direct.sharing.begin();
        direct
    }

    /// A próxima imagem, e se o quadro dela se decodifica sozinho.
    fn next(&self) -> (bool, Picture) {
        match wait(LONG, self.sharing.next(true)) {
            Shared::Frame(frame) => {
                let key = frame.key;
                self.viewer.push(frame, true);
                (key, self.viewer.see().1)
            }
            other => panic!("{other:?}"),
        }
    }
}

impl Drop for Direct {
    fn drop(&mut self) {
        self.listener.close();
    }
}

#[test]
#[ignore = "exige runner descartável com a gravação da tela já permitida"]
fn acesso_direto_recusa_outro_monitor_e_so_mostra_o_autorizado() {
    assert!(is_disposable());
    let display = Mac.primary_display(false).expect("permissão de tela");
    let (sharing, outlet) = Sharing::new();
    let mut other = display;
    other[0] ^= 1;
    let refused = Mac.share_display(Format::H264, outlet, other);
    assert_eq!(
        wait(LONG, sharing.next(true)),
        Shared::Ended(End::SourceGone)
    );
    drop(refused);

    let (sharing, outlet) = Sharing::new();
    let authorized = Mac.share_display(Format::H264, outlet, display);
    assert!(matches!(
        wait(LONG, sharing.next(true)),
        Shared::Chosen(Some(_))
    ));
    sharing.begin();
    assert!(matches!(wait(LONG, sharing.next(true)), Shared::Frame(_)));
    drop(authorized);
    assert_eq!(
        wait(LONG, sharing.next(true)),
        Shared::Ended(End::Cancelled)
    );
}

#[test]
fn o_monitor_chega_inteiro_e_no_tamanho_pedido() {
    if !is_disposable() {
        return;
    }
    let direct = Direct::start();
    let (key, picture) = direct.next();
    assert!(key);
    let size = direct.place.size(Quality::FULL.pixels);
    assert_eq!((picture.width, picture.height), size);
    direct.sharing.refresh();
    until(|| direct.next().0);

    let small = Quality {
        pixels: 640 * 360,
        ..Quality::FULL
    };
    direct.sharing.tune(small);
    let size = direct.place.size(small.pixels);
    until(|| {
        let (_, picture) = direct.next();
        (picture.width, picture.height) == size
    });
}

#[test]
fn o_ponteiro_aparece_na_imagem() {
    if !is_disposable() {
        return;
    }
    let direct = Direct::start();
    // Dois pontos sobre o fundo da mesa, longe das janelas.
    let points = [(100, 300), (100, 500)];
    for (here, there) in [(points[0], points[1]), (points[1], points[0])] {
        let point = CGPoint::new(f64::from(here.0), f64::from(here.1));
        CGWarpMouseCursorPosition(point);
        until(|| {
            let (_, picture) = direct.next();
            // Diferença entre o ponto mais claro e o mais escuro onde a seta ficaria.
            let contrast = |(x, y): (u32, u32)| {
                let scale = direct.place.scale as u32;
                let near = (0..12 * scale).flat_map(|dx| (0..12 * scale).map(move |dy| (dx, dy)));
                let light = near.map(|(dx, dy)| picture.rgb(x * scale + dx, y * scale + dy)[1]);
                let (low, high) = light.fold((255, 0), |(low, high), v| (v.min(low), v.max(high)));
                high - low
            };
            contrast(here) > 100 && contrast(there) < 50
        });
    }
}

#[test]
fn outra_escolha_no_meio_encerra() {
    if !is_disposable() {
        return;
    }
    let direct = Direct::start();
    direct.next();
    direct.listener.begin(&main_display());
    until(|| match wait(LONG, direct.sharing.next(true)) {
        Shared::Frame(_) => false,
        other => {
            assert_eq!(other, Shared::Ended(End::SourceGone));
            true
        }
    });
}

#[test]
fn depois_do_fim_uma_escolha_nao_captura() {
    if !is_disposable() {
        return;
    }
    let left = autoreleasepool(|_| {
        let (_sharing, outlet) = Sharing::new();
        let listener = Listener::new(outlet);
        listener.finish(End::Cancelled);
        listener.begin(&main_display());
        Weak::from_retained(&listener)
    });
    // A captura e a thread do laço ainda o segurariam.
    assert!(left.load().is_none());
}

#[test]
fn encerrar_antes_da_primeira_imagem_tambem_libera() {
    if !is_disposable() {
        return;
    }
    let filter = main_display();
    for _ in 0..10 {
        let left = autoreleasepool(|_| {
            let (sharing, outlet) = Sharing::new();
            let listener = Listener::new(outlet);
            listener.begin(&filter);
            listener.close();
            let end = wait(LONG, sharing.next(true));
            assert_eq!(end, Shared::Ended(End::Cancelled));
            Weak::from_retained(&listener)
        });
        until(|| left.load().is_none());
    }
}

#[test]
fn encerrar_para_a_captura_e_libera_tudo() {
    if !is_disposable() {
        return;
    }
    for _ in 0..10 {
        let left = autoreleasepool(|_| {
            let direct = Direct::start();
            direct.next();
            direct.listener.close();
            let end = wait(LONG, direct.sharing.next(true));
            assert_eq!(end, Shared::Ended(End::Cancelled));
            Weak::from_retained(&direct.listener)
        });
        // A thread do laço e a captura do sistema também o seguram.
        until(|| left.load().is_none());
    }
}
