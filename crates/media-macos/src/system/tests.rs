//! O codificador e o decodificador de verdade, com imagens sintéticas. Nada aqui olha a tela.

use std::ptr::{NonNull, null_mut};
use std::slice;
use std::sync::mpsc::channel;
use std::thread;
use std::time::{Duration, Instant};

use kkvm_lab::Samples;
use kkvm_lab::scene::{self, Clip};
use kkvm_media::{Coded, End, Picture, Quality};
use objc2_core_foundation::{CFBoolean, CFDictionary, CFRetained, CFString, CFType};
use objc2_core_video::{
    CVPixelBufferCreate, CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRowOfPlane,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
    kCVPixelBufferIOSurfacePropertiesKey, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
};
use objc2_foundation::{NSError, NSString, ns_string};
use objc2_screen_capture_kit::{SCStreamErrorCode, SCStreamErrorDomain};
use objc2_video_toolbox::{
    VTSession, VTSessionCopyProperty, kVTCompressionPropertyKey_EncoderID,
    kVTDecompressionPropertyKey_UsingHardwareAcceleratedVideoDecoder,
    kVTVideoEncoderSpecification_EnableLowLatencyRateControl,
    kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder,
};

use super::encoder::Encoder;
use super::image::Image;
use super::{Mac, capture, decoder};
use crate::comum::{LONG, Meter, Viewer, number, until};
use crate::flow::Encoder as _;
use crate::nal;
use crate::sps::Sps;

mod direct;

/// Uma imagem como a captura a entrega. `yuv` dá a cor de um pixel, em BT.709 e de 16 a 235.
fn paint(size: (u32, u32), yuv: impl Fn(u32, u32) -> [u8; 3]) -> Image {
    let surface = CFDictionary::<CFString, CFType>::empty();
    // SAFETY: é uma constante do sistema.
    let key = unsafe { kCVPixelBufferIOSurfacePropertiesKey };
    let wanted = CFDictionary::<CFString, CFType>::from_slices(&[key], &[&surface]);
    let mut image = null_mut();
    // SAFETY: o dicionário é válido, e a função só escreve em `image`.
    let status = unsafe {
        CVPixelBufferCreate(
            None,
            size.0 as usize,
            size.1 as usize,
            kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
            Some(wanted.as_opaque()),
            NonNull::from(&mut image),
        )
    };
    assert_eq!(status, 0);
    // SAFETY: quem cria fica com uma referência.
    let image = unsafe { CFRetained::from_raw(NonNull::new(image).expect("imagem")) };
    let lock = CVPixelBufferLockFlags::empty();
    // SAFETY: a imagem é válida, e ninguém mais a usa.
    assert_eq!(unsafe { CVPixelBufferLockBaseAddress(&image, lock) }, 0);
    // Um plano com Y, e outro com um par de U e V para cada quatro pixels.
    for (plane, step) in [(0, 1), (1, 2)] {
        let start = CVPixelBufferGetBaseAddressOfPlane(&image, plane).cast::<u8>();
        let stride = CVPixelBufferGetBytesPerRowOfPlane(&image, plane);
        for row in 0..size.1 / step {
            // SAFETY: a linha é deste plano, e a imagem está presa para escrita.
            let line = unsafe {
                slice::from_raw_parts_mut(start.add(row as usize * stride), size.0 as usize)
            };
            for (x, out) in (0..).zip(line) {
                let color = yuv(x / step * step, row * step);
                *out = color[plane * (1 + x as usize % 2)];
            }
        }
    }
    // SAFETY: a imagem foi presa do mesmo jeito.
    unsafe { CVPixelBufferUnlockBaseAddress(&image, lock) };
    Image(image)
}

/// A cena de ensaio.
fn numbered(size: (u32, u32), number: u32) -> Image {
    paint(size, |x, y| {
        let [r, g, b] = scene::pixel(x, y, size, number).map(|value| f32::from(value) / 255.0);
        let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let (u, v) = ((b - y) / 1.8556, (r - y) / 1.5748);
        [16.0 + 219.0 * y, 128.0 + 224.0 * u, 128.0 + 224.0 * v].map(|value| value.round() as u8)
    })
}

/// Uma imagem em que tudo se move e nada é liso: metade é um degradê, e metade, blocos sem relação entre si.
fn busy(size: (u32, u32), number: u32) -> Image {
    paint(size, |x, y| {
        let block =
            ((x + number * 4) / 8).wrapping_mul(73_856_093) ^ (y / 8).wrapping_mul(19_349_663);
        let smooth = x + number * 3;
        let light = if y < size.1 / 2 { smooth } else { block >> 7 };
        let tint = [x / 2 + number, y / 2 + number].map(|value| 64 + (value % 128) as u8);
        [16 + (light % 219) as u8, tint[0], tint[1]]
    })
}

/// Comprime uma imagem e espera o quadro. Se o codificador a pula para caber na taxa, insiste.
fn compress(encoder: &Encoder, image: &Image, key: bool) -> Coded {
    let mut frame = None;
    until(|| {
        let (tell, done) = channel();
        encoder.encode(image, key, Instant::now(), move |frame| {
            let _ = tell.send(frame);
        });
        frame = done.recv_timeout(LONG).ok();
        frame.is_some()
    });
    frame.expect("quadro")
}

/// Abre um quadro que não depende de outros.
fn open(frame: Coded) -> Picture {
    let viewer = Viewer::new(&Mac);
    viewer.push(frame, true);
    viewer.see().1
}

/// Tipos das unidades de um quadro, sem os avisos que o codificador comum acrescenta.
fn kinds(frame: &Coded) -> Vec<u8> {
    const NOTICE: u8 = 6;
    let kinds = nal::units(&frame.bytes).map(nal::kind);
    kinds.filter(|kind| *kind != NOTICE).collect()
}

/// O que exigir para ter cada codificador: o de baixa latência e, para quem não o tem, o comum.
fn encoders() -> [Vec<&'static CFString>; 2] {
    // SAFETY: é uma constante do sistema.
    let quick = unsafe { kVTVideoEncoderSpecification_EnableLowLatencyRateControl };
    [vec![quick], vec![]]
}

#[test]
fn o_que_sai_e_o_combinado_e_volta_igual() {
    for size in [
        (1_920, 1_080),
        (1_280, 720),
        (1_080, 1_920),
        (2_202, 942),
        (640, 360),
    ] {
        let images: Vec<_> = (1..=5).map(|number| numbered(size, number)).collect();
        for wanted in encoders() {
            let encoder = Encoder::open(size, Quality::FULL, &wanted).expect("codificador");
            let viewer = Viewer::new(&Mac);
            for (expected, image) in (1..).zip(&images) {
                let key = matches!(expected, 1 | 4);
                let frame = compress(&encoder, image, key);
                assert_eq!(frame.key, key, "{size:?}, quadro {expected}");
                let kinds = kinds(&frame);
                let (head, slices) = kinds.split_at(if key { 2 } else { 0 });
                let slice = if key { 5 } else { 1 };
                assert!(
                    !slices.is_empty() && slices.iter().all(|kind| *kind == slice),
                    "{kinds:?}"
                );
                if key {
                    assert_eq!(head, [nal::SPS, nal::PPS]);
                    let sps = nal::units(&frame.bytes).next().and_then(Sps::read);
                    let sps = sps.expect("SPS");
                    assert_eq!((sps.profile, sps.size), (100, size));
                    assert!(sps.level <= 42, "nível {}", sps.level);
                    assert_eq!((sps.full, sps.matrix), (Some(false), Some(1)));
                    assert_eq!(sps.reorder.unwrap_or(0), 0);
                }
                viewer.push(frame, true);
                let (count, picture) = viewer.see();
                assert_eq!(count, u64::from(expected));
                assert_eq!((picture.width, picture.height), size);
                assert!(!picture.colors.full);
                assert_eq!(number(&picture), Ok(expected), "{size:?}");
            }
        }
    }
}

#[test]
fn outra_taxa_nao_recomeca_o_video() {
    let size = (1_280, 720);
    let mut encoder = Encoder::new(size, Quality::FULL).expect("codificador");
    assert!(compress(&encoder, &numbered(size, 1), false).key);
    encoder.tune(Quality {
        bitrate: 4_000_000,
        ..Quality::FULL
    });
    for number in 2..=4 {
        assert_eq!(
            kinds(&compress(&encoder, &numbered(size, number), false)),
            [1]
        );
    }
}

#[test]
fn a_faixa_inteira_e_dita_e_nao_convertida() {
    let size = (640, 360);
    let encoder = Encoder::new(size, Quality::FULL).expect("codificador");
    let narrow = compress(&encoder, &numbered(size, 5), true);
    // O mesmo quadro, em que só o bit da faixa de valores muda.
    let sps = nal::units(&narrow.bytes).next().expect("SPS");
    let wanted = Sps {
        full: Some(true),
        ..Sps::read(sps).expect("SPS")
    };
    let other = (0..sps.len() * 8).find_map(|bit| {
        let mut other = sps.to_vec();
        other[bit / 8] ^= 0x80 >> (bit % 8);
        (Sps::read(&other) == Some(wanted)).then_some(other)
    });
    let mut bytes = narrow.bytes.to_vec();
    bytes[nal::MARK.len()..][..sps.len()].copy_from_slice(&other.expect("o bit da faixa"));
    let wide = Coded {
        bytes: bytes.into(),
        ..narrow.clone()
    };
    let (narrow, wide) = (open(narrow), open(wide));
    assert_eq!((narrow.colors.full, wide.colors.full), (false, true));
    let line = |picture: &Picture| picture.planes.plane(0).bytes[..640].to_vec();
    assert_eq!(line(&narrow), line(&wide));
}

#[test]
fn cada_erro_da_captura_tem_um_fim() {
    let reason = |code, domain: &NSString| capture::reason(&NSError::new(code, domain));
    // SAFETY: é uma constante do sistema.
    let ours = unsafe { SCStreamErrorDomain };
    for (code, end) in [
        (SCStreamErrorCode::UserDeclined, End::Denied),
        (SCStreamErrorCode::UserStopped, End::Cancelled),
        (SCStreamErrorCode::NoCaptureSource, End::SourceGone),
        (SCStreamErrorCode::NoDisplayList, End::SourceGone),
        (SCStreamErrorCode::InternalError, End::Failed),
    ] {
        assert_eq!(reason(code.0, ours), end);
    }
    let same_number = SCStreamErrorCode::UserStopped.0;
    assert_eq!(reason(same_number, ns_string!("outro")), End::Failed);
}

fn property(session: &VTSession, key: &CFString) -> Option<CFRetained<CFType>> {
    let mut value: *mut CFType = null_mut();
    // SAFETY: a função só escreve em `value`, e quem copia fica com uma referência.
    unsafe {
        VTSessionCopyProperty(session, key, None, (&raw mut value).cast());
        Some(CFRetained::from_raw(NonNull::new(value)?))
    }
}

/// Qual codificador, dos que atendem a `wanted`, e qual decodificador o sistema escolheu, e se são da placa.
fn describe(encoder: &Encoder, size: (u32, u32), wanted: &[&CFString]) -> String {
    // SAFETY: são constantes do sistema.
    let (name, hardware, decodes) = unsafe {
        (
            kVTCompressionPropertyKey_EncoderID,
            kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder,
            kVTDecompressionPropertyKey_UsingHardwareAcceleratedVideoDecoder,
        )
    };
    let name = property(&encoder.session, name).and_then(|name| name.downcast::<CFString>().ok());
    // O de baixa latência não responde se é da placa. Exigir que seja também responde.
    let strict = [wanted, &[hardware]].concat();
    let strict = Encoder::open(size, Quality::FULL, &strict).is_some();
    let decoder = decoder::sample().expect("decodificador");
    let decodes = property(&decoder.session, decodes)
        .and_then(|value| value.downcast::<CFBoolean>().ok())
        .is_some_and(|value| value.as_bool());
    let place = |hardware| if hardware { "placa" } else { "software" };
    format!(
        "comprimido por {} ({}), aberto por {}",
        name.map_or_else(|| "?".into(), |name| name.to_string()),
        place(strict),
        place(decodes),
    )
}

/// Produz `fixtures/video/macos.h264`:
/// `KKVM_AMOSTRA=<arquivo> cargo test -p kkvm-media-macos -- --ignored gravar_amostra`
#[test]
#[ignore = "grava um arquivo"]
fn gravar_amostra() {
    let path = std::env::var_os("KKVM_AMOSTRA").expect("KKVM_AMOSTRA");
    let size = (640, 360);
    let encoder = Encoder::new(size, Quality::FULL).expect("codificador");
    println!("{}", describe(&encoder, size, &encoders()[0]));
    let frames = (1..=12).map(|number| {
        let frame = compress(&encoder, &numbered(size, number), matches!(number, 1 | 7));
        (frame.key, frame.bytes.to_vec())
    });
    std::fs::write(path, Clip(frames.collect()).to_bytes()).expect("arquivo gravado");
}

/// Mede a compressão e a abertura com cada codificador, no ritmo do vídeo e com tudo mudando a cada quadro:
/// `cargo test --release -p kkvm-media-macos -- --ignored --nocapture medir`
#[test]
#[ignore = "mede por um minuto e meio"]
fn medir() {
    for (size, rate) in [((1_920, 1_080), 60), ((1_280, 720), 30)] {
        let quality = Quality {
            rate,
            ..Quality::FULL
        };
        let images: Vec<_> = (0..60).map(|number| busy(size, number)).collect();
        for wanted in encoders() {
            let Some(encoder) = Encoder::open(size, quality, &wanted) else {
                println!("sem codificador de baixa latência");
                continue;
            };
            let (width, height) = size;
            let about = describe(&encoder, size, &wanted);
            println!("{width} × {height} a {rate}: {about}");
            measure(encoder, &images, rate);
        }
    }
}

/// Comprime e abre `rate` quadros por segundo.
fn measure(encoder: Encoder, images: &[Image], rate: u32) {
    const SECONDS: u32 = 20;
    let (tell, frames) = channel::<(Coded, Duration)>();
    let (meter, start) = (Meter::start(), Instant::now());
    let watcher = thread::spawn(move || {
        let viewer = Viewer::new(&Mac);
        let (mut compressed, mut opened) = (Samples::default(), Samples::default());
        let mut bytes = 0;
        for (frame, took) in frames {
            compressed.add(took);
            bytes += frame.bytes.len();
            let start = Instant::now();
            viewer.push(frame, true);
            viewer.see();
            opened.add(start.elapsed());
        }
        (compressed, opened, bytes)
    });
    for index in 0..rate * SECONDS {
        let due = start + Duration::from_secs(1) * index / rate;
        thread::sleep(due.saturating_duration_since(Instant::now()));
        let (tell, image) = (tell.clone(), &images[index as usize % images.len()]);
        let at = Instant::now();
        encoder.encode(image, index == 0, at, move |frame| {
            let _ = tell.send((frame, at.elapsed()));
        });
    }
    // Os que ainda estão no codificador saem antes de ele fechar.
    drop((encoder, tell));
    let (compressed, opened, bytes) = watcher.join().expect("sem pânico");
    let seconds = start.elapsed().as_secs_f64();
    println!("  comprimir: {}", compressed.summary());
    println!("  abrir:     {}", opened.summary());
    println!(
        "  {:.1} quadros por segundo, {:.1} Mbit/s",
        compressed.len() as f64 / seconds,
        bytes as f64 * 8.0 / seconds / 1e6,
    );
    println!("  {}", meter.summary());
}
