//! Compressão em H.264.

use std::cell::Cell;
use std::ffi::c_int;
use std::ptr::{NonNull, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use block2::RcBlock;
use kkvm_media::{Coded, Quality};
use objc2::rc::autoreleasepool;
use objc2_core_foundation::{CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_media::{
    CMFormatDescription, CMSampleBuffer, CMTime,
    CMVideoFormatDescriptionGetH264ParameterSetAtIndex, kCMSampleAttachmentKey_NotSync,
    kCMTimeInvalid, kCMVideoCodecType_H264,
};
use objc2_core_video::{
    kCVImageBufferColorPrimaries_ITU_R_709_2, kCVImageBufferTransferFunction_ITU_R_709_2,
    kCVImageBufferYCbCrMatrix_ITU_R_709_2,
};
use objc2_video_toolbox::{
    VTCompressionSession, VTEncodeInfoFlags, VTSessionSetProperty,
    kVTCompressionPropertyKey_AllowFrameReordering, kVTCompressionPropertyKey_AverageBitRate,
    kVTCompressionPropertyKey_ColorPrimaries, kVTCompressionPropertyKey_ExpectedFrameRate,
    kVTCompressionPropertyKey_MaxKeyFrameInterval,
    kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration, kVTCompressionPropertyKey_ProfileLevel,
    kVTCompressionPropertyKey_RealTime, kVTCompressionPropertyKey_TransferFunction,
    kVTCompressionPropertyKey_YCbCrMatrix, kVTEncodeFrameOptionKey_ForceKeyFrame,
    kVTProfileLevel_H264_High_AutoLevel, kVTVideoEncoderSpecification_EnableLowLatencyRateControl,
};

use super::image::Image;
use crate::{flow, nal};

/// Um codificador aberto, para imagens de um tamanho só.
pub(super) struct Encoder {
    pub(super) session: CFRetained<VTCompressionSession>,
    quality: Quality,
    start: Instant,
    failed: Arc<AtomicBool>,
}

impl Encoder {
    /// Abre o codificador de baixa latência ou, se este computador não o tem, o comum.
    pub(super) fn new(size: (u32, u32), quality: Quality) -> Option<Self> {
        // SAFETY: é uma constante do sistema.
        let quick = unsafe { kVTVideoEncoderSpecification_EnableLowLatencyRateControl };
        autoreleasepool(|_| {
            Self::open(size, quality, &[quick]).or_else(|| Self::open(size, quality, &[]))
        })
    }

    /// Abre um codificador que atenda a todas as exigências.
    pub(super) fn open(size: (u32, u32), quality: Quality, wanted: &[&CFString]) -> Option<Self> {
        let mut session = null_mut();
        // SAFETY: os textos e o dicionário são válidos, e a função só escreve em `session`. Sem uma saída
        // comum, cada quadro leva a sua.
        let status = unsafe {
            VTCompressionSession::create(
                None,
                i32::try_from(size.0).ok()?,
                i32::try_from(size.1).ok()?,
                kCMVideoCodecType_H264,
                Some(yes(wanted).as_opaque()),
                None,
                None,
                None,
                null_mut(),
                NonNull::from(&mut session),
            )
        };
        let session = NonNull::new(session).filter(|_| status == 0)?;
        let encoder = Self {
            // SAFETY: quem cria a sessão fica com uma referência a ela.
            session: unsafe { CFRetained::from_raw(session) },
            quality,
            start: Instant::now(),
            failed: Arc::default(),
        };
        encoder.prepare().then_some(encoder)
    }

    /// Falso se o que sairia não é o que combinamos com quem assiste.
    fn prepare(&self) -> bool {
        // SAFETY: são constantes do sistema.
        unsafe {
            self.set(kVTCompressionPropertyKey_RealTime, CFBoolean::new(true));
            // Um quadro que se decodifica sozinho só sai quando alguém pede.
            let never = CFNumber::new_i32(i32::MAX);
            self.set(kVTCompressionPropertyKey_MaxKeyFrameInterval, &never);
            let unlimited = CFNumber::new_i32(0);
            self.set(
                kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration,
                &unlimited,
            );
            self.pace();
            self.set(
                kVTCompressionPropertyKey_ColorPrimaries,
                kCVImageBufferColorPrimaries_ITU_R_709_2,
            );
            self.set(
                kVTCompressionPropertyKey_TransferFunction,
                kCVImageBufferTransferFunction_ITU_R_709_2,
            );
            self.set(
                kVTCompressionPropertyKey_YCbCrMatrix,
                kCVImageBufferYCbCrMatrix_ITU_R_709_2,
            );
            self.set(
                kVTCompressionPropertyKey_AllowFrameReordering,
                CFBoolean::new(false),
            ) && self.set(
                kVTCompressionPropertyKey_ProfileLevel,
                kVTProfileLevel_H264_High_AutoLevel,
            )
        }
    }

    fn set(&self, key: &CFString, value: &CFType) -> bool {
        // SAFETY: a sessão é válida, e uma propriedade que ela não aceita só devolve um erro.
        unsafe { VTSessionSetProperty(&self.session, key, Some(value)) == 0 }
    }

    fn pace(&self) {
        let number = |value: u32| CFNumber::new_i32(i32::try_from(value).unwrap_or(i32::MAX));
        // SAFETY: são constantes do sistema.
        let (bits, frames) = unsafe {
            (
                kVTCompressionPropertyKey_AverageBitRate,
                kVTCompressionPropertyKey_ExpectedFrameRate,
            )
        };
        self.set(bits, &number(self.quality.bitrate));
        self.set(frames, &number(self.quality.rate));
    }
}

impl flow::Encoder for Encoder {
    type Image = Image;

    fn tune(&mut self, quality: Quality) {
        if self.quality != quality {
            self.quality = quality;
            self.pace();
        }
    }

    fn has_failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    fn encode(
        &self,
        image: &Image,
        key: bool,
        at: Instant,
        done: impl FnOnce(Coded) + Send + 'static,
    ) {
        let (done, failed) = (Cell::new(Some(done)), self.failed.clone());
        let output = RcBlock::new(
            move |status: i32, _: VTEncodeInfoFlags, sample: *mut CMSampleBuffer| {
                if status != 0 {
                    failed.store(true, Ordering::Relaxed);
                }
                // SAFETY: a amostra, quando existe, vale durante esta chamada.
                let sample = unsafe { sample.as_ref() }.filter(|_| status == 0);
                if let Some(frame) = sample.and_then(|sample| coded(sample, at))
                    && let Some(done) = done.take()
                {
                    done(frame);
                }
            },
        );
        // SAFETY: é uma constante do sistema.
        let force = key.then(|| yes(&[unsafe { kVTEncodeFrameOptionKey_ForceKeyFrame }]));
        let micros = self.start.elapsed().as_micros() as i64;
        // SAFETY: a imagem e as opções são válidas, e o sistema guarda as referências de que precisa. O bloco
        // roda uma vez, talvez em outra thread, e só leva o que pode ir com ele.
        let status = autoreleasepool(|_| unsafe {
            self.session.encode_frame_with_output_handler(
                &image.0,
                CMTime::new(micros, 1_000_000),
                kCMTimeInvalid,
                force.as_deref().map(CFDictionary::as_opaque),
                null_mut(),
                RcBlock::as_ptr(&output),
            )
        });
        if status != 0 {
            self.failed.store(true, Ordering::Relaxed);
        }
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: a sessão é válida. Os quadros pendentes saem antes, para cada um devolver a sua vez.
        unsafe {
            self.session.complete_frames(kCMTimeInvalid);
            self.session.invalidate();
        }
    }
}

/// Um dicionário que liga estas opções.
fn yes(options: &[&CFString]) -> CFRetained<CFDictionary<CFString, CFType>> {
    let on: &CFType = CFBoolean::new(true);
    CFDictionary::from_slices(options, &vec![on; options.len()])
}

/// Passa um quadro do sistema para a forma em que ele anda na conexão.
fn coded(sample: &CMSampleBuffer, at: Instant) -> Option<Coded> {
    let key = is_key(sample);
    let mut bytes = Vec::new();
    // SAFETY: a amostra é válida, e cada função devolve uma referência própria.
    let (data, format) = unsafe { (sample.data_buffer()?, sample.format_description()) };
    if key {
        each_parameter(&*format?, |unit| {
            bytes.extend(nal::MARK);
            bytes.extend(unit);
        });
    }
    let start = bytes.len();
    // SAFETY: os dados são válidos.
    let length = unsafe { data.data_length() };
    bytes.resize(start + length, 0);
    let frame = &mut bytes[start..];
    let destination = NonNull::new(frame.as_mut_ptr())?.cast();
    // SAFETY: cabem exatamente `length` bytes no destino.
    let status = unsafe { data.copy_data_bytes(0, length, destination) };
    (status == 0 && nal::mark(frame)).then(|| Coded {
        key,
        at,
        bytes: bytes.into(),
    })
}

/// Só os quadros que dependem de outros trazem o aviso.
fn is_key(sample: &CMSampleBuffer) -> bool {
    // SAFETY: a lista tem um dicionário por quadro, com textos como chaves.
    let depends = unsafe {
        sample.sample_attachments_array(false).and_then(|all| {
            let frames = all.cast_unchecked::<CFDictionary<CFString, CFType>>();
            frames.get(0)?.get(kCMSampleAttachmentKey_NotSync)
        })
    };
    let depends = depends.and_then(|value| value.downcast::<CFBoolean>().ok());
    !depends.is_some_and(|value| value.as_bool())
}

/// Passa por cada SPS e PPS.
fn each_parameter(format: &CMFormatDescription, mut each: impl FnMut(&[u8])) {
    for index in 0.. {
        let (mut start, mut length) = (std::ptr::null(), 0);
        // SAFETY: a função só escreve nas duas variáveis, e recusa um índice que não existe.
        let status = unsafe {
            CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
                format,
                index,
                &mut start,
                &mut length,
                null_mut(),
                null_mut::<c_int>(),
            )
        };
        if status != 0 || start.is_null() {
            return;
        }
        // SAFETY: os bytes são do formato, que continua vivo durante a chamada.
        each(unsafe { std::slice::from_raw_parts(start, length) });
    }
}
