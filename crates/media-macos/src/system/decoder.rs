//! Decodificação de H.264.

use std::ptr::{NonNull, null, null_mut};
use std::sync::{Arc, Mutex, PoisonError};

use block2::RcBlock;
use kkvm_media::{Colors, Layout, Picture, Reel};
use objc2::rc::autoreleasepool;
use objc2_core_foundation::{CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_media::{
    CMBlockBuffer, CMFormatDescription, CMSampleBuffer, CMTime,
    CMVideoFormatDescriptionCreateFromH264ParameterSets, kCMBlockBufferAssureMemoryNowFlag,
};
use objc2_core_video::{
    CVImageBuffer, kCVPixelBufferPixelFormatTypeKey,
    kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
    kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
};
use objc2_video_toolbox::{
    VTDecodeFrameFlags, VTDecodeInfoFlags, VTDecompressionSession, VTSessionSetProperty,
    kVTDecompressionPropertyKey_RealTime,
};

use super::image::{Image, Mapped};
use crate::nal;
use crate::sps::Sps;

/// Parâmetros de um vídeo de 1080p, para perguntar se o sistema o abriria.
const SAMPLE: [&[u8]; 2] = [
    &[
        0x27, 0x64, 0x00, 0x2A, 0xAC, 0x13, 0x14, 0x50, 0x1E, 0x00, 0x89, 0xF9, 0x66, 0xA0, 0x20,
        0x20, 0x20, 0xF0, 0x80, 0x42, 0x58,
    ],
    &[0x28, 0xEE, 0x3C, 0xB0],
];

/// O decodificador que este computador usaria, se tem um.
pub(super) fn sample() -> Option<Decoder> {
    autoreleasepool(|_| Decoder::new(Format::new(&SAMPLE)?))
}

/// Abre os quadros até a imagem acabar. Volta antes disso se este computador não consegue mais.
pub(super) fn run(reel: &Reel) {
    let mut decoder: Option<Decoder> = None;
    while let Some(frame) = reel.next() {
        let opened = autoreleasepool(|_| {
            if frame.key {
                let parameters = parameters(&frame.bytes);
                if decoder.as_ref().is_none_or(|d| !d.format.is(&parameters)) {
                    // Parâmetros sem sentido são culpa do quadro. Uma sessão que não abre, não.
                    let format = Format::new(&parameters).ok_or(Trouble::Frame)?;
                    decoder = Some(Decoder::new(format).ok_or(Trouble::Decoder)?);
                }
            }
            let decoder = decoder.as_ref().ok_or(Trouble::Frame)?;
            decoder.open(&frame.bytes).ok_or(Trouble::Frame)
        });
        match opened {
            Ok(picture) => reel.show(picture),
            Err(Trouble::Frame) => {
                // A sessão pode não prestar mais. O próximo começo abre outra.
                decoder = None;
                reel.reject();
            }
            Err(Trouble::Decoder) => return,
        }
    }
}

enum Trouble {
    Frame,
    Decoder,
}

/// SPS e PPS de um quadro.
fn parameters(frame: &[u8]) -> Vec<&[u8]> {
    let wanted = |unit: &&[u8]| matches!(nal::kind(unit), nal::SPS | nal::PPS);
    nal::units(frame).filter(wanted).collect()
}

/// O que um vídeo diz de si antes das imagens.
struct Format {
    description: CFRetained<CMFormatDescription>,
    parameters: Vec<Vec<u8>>,
    sps: Sps,
}

impl Format {
    fn new(parameters: &[&[u8]]) -> Option<Self> {
        let sps = parameters
            .iter()
            .filter(|unit| nal::kind(unit) == nal::SPS)
            .map(|unit| Sps::read(unit))
            .collect::<Option<Vec<_>>>()?;
        let sps = *sps.first()?;
        let starts: Vec<NonNull<u8>> = parameters
            .iter()
            .map(|unit| NonNull::from(*unit).cast())
            .collect();
        let lengths: Vec<usize> = parameters.iter().map(|unit| unit.len()).collect();
        let mut description = null();
        // SAFETY: as listas têm o tamanho informado, apontam para as unidades e só são lidas. A função só
        // escreve em `description`.
        let status = unsafe {
            CMVideoFormatDescriptionCreateFromH264ParameterSets(
                None,
                parameters.len(),
                NonNull::from(starts.as_slice()).cast(),
                NonNull::from(lengths.as_slice()).cast(),
                nal::MARK.len() as i32,
                NonNull::from(&mut description),
            )
        };
        let description = NonNull::new(description.cast_mut()).filter(|_| status == 0)?;
        Some(Self {
            // SAFETY: quem cria fica com uma referência.
            description: unsafe { CFRetained::from_raw(description) },
            parameters: parameters.iter().map(|unit| unit.to_vec()).collect(),
            sps,
        })
    }

    fn is(&self, parameters: &[&[u8]]) -> bool {
        self.parameters == parameters
    }
}

pub(super) struct Decoder {
    pub(super) session: CFRetained<VTDecompressionSession>,
    format: Format,
}

impl Decoder {
    fn new(format: Format) -> Option<Self> {
        // A mesma faixa de valores do vídeo: converter custaria uma cópia.
        let layout = match format.sps.full {
            Some(true) => kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
            _ => kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
        };
        let layout = CFNumber::new_i32(layout as i32);
        // SAFETY: é uma constante do sistema.
        let key = unsafe { kCVPixelBufferPixelFormatTypeKey };
        let wanted = CFDictionary::<CFString, CFType>::from_slices(&[key], &[&layout]);
        let mut session = null_mut();
        // SAFETY: o formato e o dicionário são válidos, e a função só escreve em `session`. Sem uma saída
        // comum, cada quadro leva a sua.
        let status = unsafe {
            VTDecompressionSession::create(
                None,
                &format.description,
                None,
                Some(wanted.as_opaque()),
                null(),
                NonNull::from(&mut session),
            )
        };
        let session = NonNull::new(session).filter(|_| status == 0)?;
        // SAFETY: quem cria a sessão fica com uma referência a ela.
        let session = unsafe { CFRetained::from_raw(session) };
        // SAFETY: a sessão é válida. Se ela não aceita a propriedade, só devolve um erro.
        unsafe {
            VTSessionSetProperty(
                &session,
                kVTDecompressionPropertyKey_RealTime,
                Some(CFBoolean::new(true)),
            );
        }
        Some(Self { session, format })
    }

    /// Abre um quadro e espera por ele.
    fn open(&self, frame: &[u8]) -> Option<Picture> {
        let sample = pack(frame, &self.format.description)?;
        let opened = Arc::new(Mutex::new(None));
        let slot = opened.clone();
        let output = RcBlock::new(
            move |status: i32,
                  _: VTDecodeInfoFlags,
                  image: *mut CVImageBuffer,
                  _: CMTime,
                  _: CMTime| {
                if let Some(image) = NonNull::new(image).filter(|_| status == 0) {
                    // SAFETY: a imagem vale durante esta chamada, e a referência a mantém depois.
                    let image = Image(unsafe { CFRetained::retain(image) });
                    *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(image);
                }
            },
        );
        // SAFETY: a amostra é válida. Sem pedir o contrário, a saída é chamada antes de a função voltar.
        let status = unsafe {
            self.session.decode_frame_with_output_handler(
                &sample,
                VTDecodeFrameFlags::empty(),
                null_mut(),
                RcBlock::as_ptr(&output),
            )
        };
        let image = opened
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .filter(|_| status == 0)?;
        let (width, height) = image.size();
        Some(Picture {
            width,
            height,
            layout: Layout::Nv12,
            colors: Colors {
                matrix: self.format.sps.weights(),
                full: image.is_full(),
            },
            planes: Arc::new(Mapped::new(image)?),
        })
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: a sessão é válida e não é mais usada. As imagens que já saíram continuam vivas.
        unsafe { self.session.invalidate() };
    }
}

/// Junta os pedaços de um quadro na forma em que o sistema os lê: o tamanho antes de cada um.
fn pack(frame: &[u8], format: &CMFormatDescription) -> Option<CFRetained<CMSampleBuffer>> {
    let slices = nal::units(frame).filter(|unit| nal::is_slice(unit));
    let length: usize = slices
        .clone()
        .map(|unit| nal::MARK.len() + unit.len())
        .sum();
    if length == 0 {
        return None;
    }
    let mut block = null_mut();
    // SAFETY: sem um endereço, o sistema reserva `length` bytes na hora. A função só escreve em `block`.
    let status = unsafe {
        CMBlockBuffer::create_with_memory_block(
            None,
            null_mut(),
            length,
            None,
            null(),
            0,
            length,
            kCMBlockBufferAssureMemoryNowFlag,
            NonNull::from(&mut block),
        )
    };
    let block = NonNull::new(block).filter(|_| status == 0)?;
    // SAFETY: quem cria fica com uma referência.
    let block = unsafe { CFRetained::from_raw(block) };
    let mut at = 0;
    let mut put = |bytes: &[u8]| {
        // SAFETY: os bytes são só lidos, e o sistema recusa o que passar do fim do bloco.
        let status = unsafe {
            CMBlockBuffer::replace_data_bytes(NonNull::from(bytes).cast(), &block, at, bytes.len())
        };
        at += bytes.len();
        status == 0
    };
    for unit in slices {
        let size = u32::try_from(unit.len()).ok()?.to_be_bytes();
        if !put(&size) || !put(unit) {
            return None;
        }
    }
    let mut sample = null_mut();
    // SAFETY: há um quadro só, com o tamanho do bloco inteiro e sem horário. A função só escreve em `sample`.
    let status = unsafe {
        CMSampleBuffer::create_ready(
            None,
            Some(&block),
            Some(format),
            1,
            0,
            null(),
            1,
            &length,
            NonNull::from(&mut sample),
        )
    };
    let sample = NonNull::new(sample).filter(|_| status == 0)?;
    // SAFETY: quem cria fica com uma referência.
    Some(unsafe { CFRetained::from_raw(sample) })
}
