//! Uma janela com a cena de ensaio, que muda sozinha.

use std::mem;
use std::ptr::{NonNull, null};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use kkvm_lab::scene;
use kkvm_media::{Area, Picture};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBackingStoreType, NSScreen, NSScreenSaverWindowLevel, NSWindow, NSWindowStyleMask,
};
use objc2_core_foundation::{CFData, CFRetained, CFType, CGRect};
use objc2_core_graphics::{
    CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo, kCGColorSpaceSRGB,
};
use objc2_foundation::NSTimer;
use objc2_quartz_core::{CATransaction, kCAFilterNearest};

/// Quadrados da cena, por linha e por coluna. Uma imagem com um pixel para cada um já a descreve.
const GRID: (u32, u32) = (16, 9);
/// O dobro do ritmo de uma tela comum, para nenhum quadro dela repetir o anterior.
const PERIOD: f64 = 1.0 / 120.0;

type Times = Arc<Mutex<Vec<Instant>>>;

pub struct Scene {
    /// Onde a janela fica no monitor: esquerda, topo, largura e altura, em frações dele.
    place: [f64; 4],
    /// Quando cada número foi para a janela.
    times: Times,
}

impl Scene {
    /// Cobre a parte livre do monitor que ocupa `area`, até o programa acabar.
    pub fn open(area: Area) -> Option<Self> {
        let times = Times::default();
        let mut place = None;
        DispatchQueue::main().exec_sync(|| place = cover(area, times.clone()));
        Some(Self {
            place: place?,
            times,
        })
    }

    /// O número da cena na imagem do monitor.
    pub fn read(&self, picture: &Picture) -> Result<u32, String> {
        let [left, top, width, height] = self.place;
        let across = |part: f64| (part * f64::from(picture.width)).round() as u32;
        let down = |part: f64| (part * f64::from(picture.height)).round() as u32;
        let (x0, y0) = (across(left), down(top));
        let size = (across(width), down(height));
        scene::read(size, |x, y| picture.rgb(x0 + x, y0 + y))
    }

    /// Há quanto tempo este número foi para a janela.
    pub fn age(&self, number: u32) -> Option<Duration> {
        let times = self.times.lock().expect("sem pânico");
        times.get(number as usize).map(Instant::elapsed)
    }
}

fn cover(area: Area, times: Times) -> Option<[f64; 4]> {
    let mtm = MainThreadMarker::new()?;
    let screens = NSScreen::screens(mtm).to_vec();
    // O AppKit conta a altura para cima, a partir do pé do primeiro monitor.
    let ground = screens.first()?.frame().size.height;
    let top = |frame: CGRect| ground - frame.origin.y - frame.size.height;
    let (x, y) = (f64::from(area.x), f64::from(area.y));
    let chosen = |screen: &&Retained<NSScreen>| {
        let frame = screen.frame();
        (frame.origin.x, top(frame)) == (x, y)
    };
    let free = screens.iter().find(chosen)?.visibleFrame();
    // SAFETY: a chamada é da thread principal, e ninguém fecha esta janela.
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            free,
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    let view = window.contentView()?;
    view.setWantsLayer(true);
    let layer = view.layer()?;
    // SAFETY: é uma constante do sistema.
    layer.setMagnificationFilter(unsafe { kCAFilterNearest });
    // Acima dos avisos do sistema, que esconderiam parte dela.
    window.setLevel(NSScreenSaverWindowLevel);
    window.orderFrontRegardless();
    mem::forget(window);

    let draw = RcBlock::new(move |_: NonNull<NSTimer>| {
        let mut times = times.lock().expect("sem pânico");
        let picture = picture(times.len() as u32);
        let picture: Option<&CFType> = picture.as_deref().map(|picture| &**picture);
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        // SAFETY: uma camada aceita um `CGImage`.
        unsafe { layer.setContents(picture.map(AsRef::<AnyObject>::as_ref)) };
        CATransaction::commit();
        times.push(Instant::now());
    });
    // SAFETY: o temporizador fica na thread principal, e o bloco só roda nela.
    unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(PERIOD, true, &draw) };
    let (width, height) = (f64::from(area.width), f64::from(area.height));
    Some([
        (free.origin.x - x) / width,
        (top(free) - y) / height,
        free.size.width / width,
        free.size.height / height,
    ])
}

/// A cena com um pixel por quadrado.
fn picture(number: u32) -> Option<CFRetained<CGImage>> {
    let bytes = CFData::from_bytes(&scene::bgra(GRID, number));
    let bytes = CGDataProvider::with_cf_data(Some(&bytes));
    // SAFETY: é uma constante do sistema.
    let colors = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }));
    let order = CGImageAlphaInfo::NoneSkipFirst.0 | CGImageByteOrderInfo::Order32Little.0;
    let (width, height) = (GRID.0 as usize, GRID.1 as usize);
    // SAFETY: sem uma tabela de conversão, os valores valem como estão.
    unsafe {
        CGImage::new(
            width,
            height,
            8,
            32,
            4 * width,
            colors.as_deref(),
            CGBitmapInfo(order),
            bytes.as_deref(),
            null(),
            false,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }
}
