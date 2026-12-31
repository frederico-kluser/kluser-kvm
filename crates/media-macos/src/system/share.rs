//! Um compartilhamento, do seletor até o último quadro.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use kkvm_media::{Area, Closer, End, Outlet, Quality};
use objc2::rc::Retained;
use objc2::{AnyThread, DefinedClass, Message, define_class, msg_send};
use objc2_core_media::CMSampleBuffer;
use objc2_foundation::{NSError, NSObject, NSObjectProtocol};
use objc2_screen_capture_kit::{
    SCContentFilter, SCContentSharingPicker, SCContentSharingPickerObserver, SCStream,
    SCStreamDelegate, SCStreamOutput, SCStreamOutputType,
};

use super::capture::{self, Capture};
use super::encoder::Encoder;
use super::image::Image;
use super::{direct, picker, screens, spawn};
use crate::flow::{self, Form, News, Stage};
use crate::place::Place;
use crate::slot::Slot;

/// Abre o seletor. Descartar o que volta encerra.
pub(super) fn share(outlet: Outlet) -> Closer {
    if !screens::exist() {
        outlet.end(End::NoMonitor);
        return Closer::new(|| ());
    }
    let listener = Listener::new(outlet);
    picker::open(listener.clone());
    Closer::new(move || listener.close())
}

pub(super) struct Session {
    outlet: Outlet,
    slot: Slot<News<Image>>,
    over: AtomicBool,
    capture: Mutex<Option<Capture>>,
    /// Presente só quando o par recebeu acesso a um monitor específico.
    display: Option<[u8; 16]>,
}

define_class!(
    // SAFETY: `NSObject` não exige nada de quem o estende, e `Listener` não implementa `Drop`.
    #[unsafe(super(NSObject))]
    #[ivars = Session]
    /// Um compartilhamento, para o sistema avisar o que acontece com ele, em threads quaisquer.
    pub(super) struct Listener;

    unsafe impl NSObjectProtocol for Listener {}

    unsafe impl SCContentSharingPickerObserver for Listener {
        #[unsafe(method(contentSharingPicker:didUpdateWithFilter:forStream:))]
        fn chosen(
            &self,
            _: &SCContentSharingPicker,
            filter: &SCContentFilter,
            _: Option<&SCStream>,
        ) {
            self.begin(filter);
        }

        #[unsafe(method(contentSharingPicker:didCancelForStream:))]
        fn cancelled(&self, _: &SCContentSharingPicker, _: Option<&SCStream>) {
            self.finish(End::Cancelled);
        }

        #[unsafe(method(contentSharingPickerStartDidFailWithError:))]
        fn refused(&self, error: &NSError) {
            self.finish(capture::reason(error));
        }
    }

    unsafe impl SCStreamOutput for Listener {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn sample(&self, _: &SCStream, sample: &CMSampleBuffer, _: SCStreamOutputType) {
            if let Some(news) = capture::read(sample) {
                self.ivars().slot.put(news);
            }
        }
    }

    unsafe impl SCStreamDelegate for Listener {
        #[unsafe(method(stream:didStopWithError:))]
        fn stopped(&self, _: &SCStream, error: &NSError) {
            self.finish(capture::reason(error));
        }
    }
);

impl Listener {
    pub(super) fn new(outlet: Outlet) -> Retained<Self> {
        Self::for_display(outlet, None)
    }

    pub(super) fn for_display(outlet: Outlet, display: Option<[u8; 16]>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(Session {
            outlet,
            display,
            slot: Slot::new(),
            over: AtomicBool::new(false),
            capture: Mutex::new(None),
        });
        // SAFETY: é o começo comum de um `NSObject`.
        unsafe { msg_send![super(this), init] }
    }

    fn capture(&self) -> MutexGuard<'_, Option<Capture>> {
        let capture = &self.ivars().capture;
        capture.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn is_over(&self) -> bool {
        self.ivars().over.load(Ordering::SeqCst)
    }

    /// A pessoa escolheu um monitor. Depois do fim, isso não vale mais.
    pub(super) fn begin(&self, filter: &SCContentFilter) {
        let mut capture = self.capture();
        if self.is_over() {
            return;
        }
        if capture.is_some() {
            // Mostrar outra coisa exige outro pedido.
            return self.finish(End::SourceGone);
        }
        let this = self.retain();
        *capture = Capture::start(filter, &this);
        if capture.is_none() || !spawn("kkvm-mostra", move || this.run()) {
            self.finish(End::Failed);
        }
    }

    fn run(&self) {
        let Session { outlet, slot, .. } = self.ivars();
        if let Err(why) = flow::run(self, outlet, slot) {
            self.finish(why);
        }
        self.close();
    }

    /// Acabou, por este motivo. Não espera por nada: serve às threads do sistema.
    pub(super) fn finish(&self, why: End) {
        self.ivars().over.store(true, Ordering::SeqCst);
        self.ivars().outlet.end(why);
        self.ivars().slot.close();
        picker::close(&self.retain());
    }

    /// Encerra tudo. Só volta quando a captura parou, mesmo se é outra thread que a para.
    pub(super) fn close(&self) {
        self.finish(End::Cancelled);
        *self.capture() = None;
    }
}

impl Stage for Listener {
    type Image = Image;
    type Encoder = Encoder;

    fn request(&self, form: Form) {
        if let Some(capture) = &mut *self.capture() {
            capture.request(form, &self.retain());
        }
    }

    fn locate(&self, place: Place) -> Result<Option<Area>, End> {
        let Some(display) = self.ivars().display else {
            return Ok(screens::locate(place));
        };
        // Também vale para os quadros repetidos quando a imagem está parada.
        if direct::matches(display, place) {
            Ok(Some(place.area()))
        } else {
            Err(End::SourceGone)
        }
    }

    fn open(&self, size: (u32, u32), quality: Quality) -> Option<Encoder> {
        Encoder::new(size, quality)
    }
}
