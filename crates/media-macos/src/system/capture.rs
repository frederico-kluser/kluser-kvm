//! A captura do monitor que a pessoa escolheu.

use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::{DispatchQoS, DispatchQueue, DispatchQueueAttr};
use kkvm_media::{End, Quality};
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_core_foundation::{CFDictionary, CFNumber, CFString, CFType, CGRect};
use objc2_core_graphics::{
    CGRectMakeWithDictionaryRepresentation, kCGColorSpaceSRGB,
    kCGDisplayStreamYCbCrMatrix_ITU_R_709_2,
};
use objc2_core_media::{CMClock, CMSampleBuffer, CMTime};
use objc2_core_video::kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange;
use objc2_foundation::{NSError, NSString};
use objc2_screen_capture_kit::{
    SCContentFilter, SCFrameStatus, SCStream, SCStreamConfiguration, SCStreamErrorCode,
    SCStreamErrorDomain, SCStreamFrameInfoScaleFactor, SCStreamFrameInfoScreenRect,
    SCStreamFrameInfoStatus, SCStreamOutputType,
};

use super::awake::Awake;
use super::image::Image;
use super::share::Listener;
use crate::flow::{Form, News, Shot};
use crate::place::Place;

/// Quanto esperar por uma resposta do sistema.
const PATIENCE: Duration = Duration::from_secs(1);
/// Imagens que o sistema mantém para esta captura. Há até quatro em uso: duas no codificador, uma à espera
/// dele e uma chegando. Sem nenhuma livre, a captura para.
const IMAGES: isize = 5;

/// Uma captura em curso. Descartar só volta quando ela parou.
pub(super) struct Capture {
    stream: Retained<SCStream>,
    form: Form,
    /// Avisa quando a captura terminou de começar, ou de parar, se acabou antes disso.
    started: Receiver<()>,
    _awake: Awake,
}

// SAFETY: `SCStream` não pertence a uma thread, e quem guarda a captura faz uma chamada por vez.
unsafe impl Send for Capture {}

impl Capture {
    /// Começa a capturar. As imagens, os erros e o fim chegam a `listener`.
    pub(super) fn start(filter: &SCContentFilter, listener: &Retained<Listener>) -> Option<Self> {
        // SAFETY: o filtro veio do seletor ou foi criado para o monitor autorizado.
        let (area, scale) = unsafe { (filter.contentRect(), filter.pointPixelScale()) };
        let form = Form::new(place(area, scale.into()), Quality::FULL);
        let urgent = DispatchQueueAttr::with_qos_class(
            DispatchQueueAttr::SERIAL,
            DispatchQoS::UserInteractive,
            0,
        );
        let queue = DispatchQueue::new("kkvm-tela", Some(&urgent));
        // SAFETY: o filtro e a configuração são válidos, e `listener` aceita chamadas de qualquer thread.
        let stream = unsafe {
            let stream = SCStream::initWithFilter_configuration_delegate(
                SCStream::alloc(),
                filter,
                &settings(form),
                Some(ProtocolObject::from_ref(&**listener)),
            );
            let output = stream.addStreamOutput_type_sampleHandlerQueue_error(
                ProtocolObject::from_ref(&**listener),
                SCStreamOutputType::Screen,
                Some(&queue),
            );
            output.ok()?;
            stream
        };
        let (tell, started) = channel();
        let (owner, running) = (listener.clone(), stream.clone());
        let done = RcBlock::new(move |error: *mut NSError| {
            let tell = tell.clone();
            // SAFETY: o erro, quando existe, vale durante esta chamada.
            if let Some(error) = unsafe { error.as_ref() } {
                owner.finish(reason(error));
            } else if owner.is_over() {
                // Acabou antes de começar, e talvez ninguém mais espere. Sem isto a captura ficaria sem dono.
                let stopped = RcBlock::new(move |_: *mut NSError| {
                    let _ = tell.send(());
                });
                // SAFETY: a captura é válida, e o bloco só leva o que pode ir para outra thread.
                return unsafe { running.stopCaptureWithCompletionHandler(Some(&stopped)) };
            }
            let _ = tell.send(());
        });
        // SAFETY: o bloco pode rodar em outra thread, e só leva o que pode ir com ele.
        unsafe { stream.startCaptureWithCompletionHandler(Some(&done)) };
        Some(Self {
            stream,
            form,
            started,
            _awake: Awake::new(),
        })
    }

    /// Muda as próximas imagens. Se o sistema se recusa, a captura não serve mais.
    pub(super) fn request(&mut self, form: Form, listener: &Retained<Listener>) {
        if self.form == form {
            return;
        }
        self.form = form;
        let owner = listener.clone();
        let done = RcBlock::new(move |error: *mut NSError| {
            // SAFETY: o erro, quando existe, vale durante esta chamada.
            if let Some(error) = unsafe { error.as_ref() } {
                owner.finish(reason(error));
            }
        });
        // SAFETY: a configuração é válida. O bloco pode rodar em outra thread, e só leva o que pode ir com ele.
        unsafe {
            self.stream
                .updateConfiguration_completionHandler(&settings(form), Some(&done));
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        // O sistema se recusa a parar o que ainda não terminou de começar.
        let _ = self.started.recv_timeout(PATIENCE);
        let (tell, stopped) = channel();
        let done = RcBlock::new(move |_: *mut NSError| {
            let _ = tell.send(());
        });
        // SAFETY: a captura é válida. O bloco pode rodar em outra thread, e só leva o que pode ir com ele.
        unsafe { self.stream.stopCaptureWithCompletionHandler(Some(&done)) };
        let _ = stopped.recv_timeout(PATIENCE);
    }
}

fn settings(form: Form) -> Retained<SCStreamConfiguration> {
    let (width, height) = form.size;
    let rate = form.rate.clamp(1, 1_000) as i32;
    // SAFETY: são valores e constantes que a configuração aceita.
    unsafe {
        let settings = SCStreamConfiguration::new();
        settings.setWidth(width as usize);
        settings.setHeight(height as usize);
        // Arredondar os lados muda um pouco a proporção. Sem isto, a sobra viraria uma faixa preta.
        settings.setPreservesAspectRatio(false);
        // Dois terços do intervalo entre quadros. Com o intervalo inteiro, o sistema pularia a imagem que
        // chegasse um pouco antes da hora.
        settings.setMinimumFrameInterval(CMTime::new(2, 3 * rate));
        settings.setPixelFormat(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange);
        settings.setColorSpaceName(kCGColorSpaceSRGB);
        settings.setColorMatrix(kCGDisplayStreamYCbCrMatrix_ITU_R_709_2);
        settings.setShowsCursor(true);
        settings.setCapturesAudio(false);
        settings.setQueueDepth(IMAGES);
        settings
    }
}

fn place(area: CGRect, scale: f64) -> Place {
    Place {
        x: area.origin.x,
        y: area.origin.y,
        width: area.size.width,
        height: area.size.height,
        scale,
    }
}

/// O que uma amostra traz. `None` se nada mudou na tela.
pub(super) fn read(sample: &CMSampleBuffer) -> Option<News<Image>> {
    // SAFETY: a lista tem um dicionário por imagem, com textos como chaves.
    let info = unsafe {
        let all = sample.sample_attachments_array(false)?;
        all.cast_unchecked::<CFDictionary<CFString, CFType>>()
            .get(0)?
    };
    let number = |key: &NSString| info.get(key.as_ref())?.downcast::<CFNumber>().ok();
    // SAFETY: são constantes do sistema.
    let (status, scale, area) = unsafe {
        (
            SCStreamFrameInfoStatus,
            SCStreamFrameInfoScaleFactor,
            SCStreamFrameInfoScreenRect,
        )
    };
    match SCFrameStatus(number(status)?.as_i64()? as isize) {
        SCFrameStatus::Complete | SCFrameStatus::Started => {}
        SCFrameStatus::Blank | SCFrameStatus::Suspended | SCFrameStatus::Stopped => {
            return Some(None);
        }
        _ => return None,
    }
    // SAFETY: a amostra é válida.
    let image = Image(unsafe { sample.image_buffer()? });
    let corners = info.get(area.as_ref())?.downcast::<CFDictionary>().ok()?;
    let mut area = CGRect::ZERO;
    // SAFETY: o dicionário só é lido, e um que não seja de um retângulo é recusado.
    if !unsafe { CGRectMakeWithDictionaryRepresentation(Some(&corners), &mut area) } {
        return None;
    }
    Some(Some(Shot {
        size: image.size(),
        image,
        place: place(area, number(scale)?.as_f64()?),
        at: shown(sample),
    }))
}

/// Quando a imagem apareceu na tela. Se ela ainda vai aparecer, agora.
fn shown(sample: &CMSampleBuffer) -> Instant {
    let now = Instant::now();
    // SAFETY: a amostra é válida, e o horário dela é deste relógio.
    let age = unsafe {
        let clock = CMClock::host_time_clock().time();
        clock.subtract(sample.presentation_time_stamp()).seconds()
    };
    let age = Duration::try_from_secs_f64(age).unwrap_or_default();
    now.checked_sub(age).unwrap_or(now)
}

/// Por que o sistema não começou, ou parou.
pub(super) fn reason(error: &NSError) -> End {
    // SAFETY: é uma constante do sistema.
    if *error.domain() != *unsafe { SCStreamErrorDomain } {
        return End::Failed;
    }
    match SCStreamErrorCode(error.code()) {
        SCStreamErrorCode::UserDeclined => End::Denied,
        // A pessoa parou pelo sistema.
        SCStreamErrorCode::UserStopped => End::Cancelled,
        // O monitor foi retirado, ou apagou.
        SCStreamErrorCode::NoDisplayList | SCStreamErrorCode::NoCaptureSource => End::SourceGone,
        _ => End::Failed,
    }
}
