//! O codificador de H.264 do Windows. Entra uma imagem, sai o quadro dela.
//!
//! O da placa vem primeiro. Antes de valer ele comprime três quadros de ensaio, que o decodificador do sistema
//! abre e confere: um que segura imagens, erra as cores ou não obedece ao pedido de quadro-chave dá lugar ao
//! próximo, e o último da fila é o da Microsoft, que só usa o processador. É ele também quem continua se o da placa
//! para no meio.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use kkvm_media::Quality;
use windows::Win32::Foundation::{E_ABORT, E_FAIL, E_NOTIMPL};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{IUnknownImpl, Interface, Ref, Result, implement};

use super::converter::extent;
use super::decoder::Decoder;
use super::gpu::{Gpu, Size};
use super::media::{Agile, Media, brings_samples, pair, read, take, write};
use crate::annexb::Packer;
use crate::proof;

/// Quanto esperar por um codificador da placa. Passado isto, ele travou.
const PATIENCE: Duration = Duration::from_secs(2);
/// Quadros entre dois que se decodificam sozinhos sem ninguém pedir: na prática, nunca.
const FOREVER: [u32; 3] = [0x7FFF_FFFF, 65_535, 3_000];
/// Menor que isto, os codificadores das placas não aceitam.
const SMALLEST: u32 = 160;

/// Comprime cada imagem com o melhor codificador para o tamanho dela.
#[derive(Default)]
pub struct Compressor {
    encoder: Option<Encoder>,
    /// Nenhum da placa serviu, ou o que servia parou. Um que trava leva segundos para ser recusado, e uma janela
    /// esticada pede um codificador novo a cada tamanho.
    is_card_out: bool,
}

impl Compressor {
    /// Comprime uma imagem e devolve o quadro dela, com `true` se ele se decodifica sozinho. É o caso quando `key` o
    /// pede e quando o codificador é outro.
    pub fn press(
        &mut self,
        gpu: &Gpu,
        image: &ID3D11Texture2D,
        quality: Quality,
        key: bool,
    ) -> Result<(bool, Vec<u8>)> {
        self.press_with(gpu, image, quality, key, Self::open)
    }

    pub(super) fn press_with(
        &mut self,
        gpu: &Gpu,
        image: &ID3D11Texture2D,
        quality: Quality,
        key: bool,
        mut open: impl FnMut(&mut Self, &Gpu, Size, Quality) -> Result<Encoder>,
    ) -> Result<(bool, Vec<u8>)> {
        let size = extent(image);
        loop {
            let (mut encoder, is_new) = match self.encoder.take() {
                Some(encoder) if encoder.size == size => (encoder, false),
                old => {
                    // O anterior sai antes: algumas placas só têm lugar para poucos.
                    drop(old);
                    (open(self, gpu, size, quality)?, true)
                }
            };
            encoder.tune(quality.bitrate);
            match encoder.press(gpu, image, key || is_new) {
                Err(_) if encoder.is_of_card => self.is_card_out = true,
                done => {
                    self.encoder = Some(encoder);
                    return done;
                }
            }
        }
    }

    /// O melhor codificador que passa no ensaio. O primeiro quadro de verdade dele precisa ser pedido como
    /// quadro-chave.
    pub fn open(&mut self, gpu: &Gpu, size: Size, quality: Quality) -> Result<Encoder> {
        if !self.is_card_out && !gpu.is_software && size.0.min(size.1) >= SMALLEST {
            let media = Media::open().ok_or(E_NOTIMPL)?;
            let candidates = media.hardware_encoders(gpu.adapter).into_iter();
            let candidates = candidates.map(|one| Encoder::hardware(gpu, one, size, quality));
            match Encoder::first_good(gpu, candidates) {
                Some(good) => return Ok(good),
                None => self.is_card_out = true,
            }
        }
        Encoder::software(gpu, size, quality)
    }

    /// Continua com um codificador já aberto.
    #[cfg(test)]
    pub fn with(encoder: Encoder) -> Self {
        Self {
            encoder: Some(encoder),
            is_card_out: false,
        }
    }

    #[cfg(test)]
    pub fn encoder(&self) -> Option<&Encoder> {
        self.encoder.as_ref()
    }
}

/// Um codificador aberto, para um tamanho.
pub struct Encoder {
    transform: IMFTransform,
    knobs: ICodecAPI,
    /// Avisos de um codificador da placa. O da Microsoft responde na hora e não os tem.
    events: Option<Events>,
    input: Input,
    /// Onde a saída é escrita, se o codificador não traz o lugar.
    output: Option<IMFSample>,
    packer: Packer,
    /// Já se procurou o cabeçalho que ele diz só ao lado do vídeo.
    has_header: bool,
    pub size: Size,
    rate: u32,
    bitrate: u32,
    began: Instant,
    last: i64,
    is_of_card: bool,
    /// De onde o sistema o tirou, se é o de uma placa.
    activate: Option<IMFActivate>,
    // Some por último: desliga a Media Foundation.
    media: Media,
}

/// Como as imagens chegam ao codificador.
enum Input {
    /// A própria textura.
    Texture,
    /// Uma cópia na memória comum, por uma textura que o processador lê.
    Memory {
        staging: ID3D11Texture2D,
        buffers: [IMFMediaBuffer; 2],
        next: usize,
    },
}

impl Encoder {
    /// O primeiro que passa no ensaio.
    pub fn first_good(gpu: &Gpu, mut all: impl Iterator<Item = Result<Self>>) -> Option<Self> {
        all.find_map(|candidate| {
            let mut encoder = candidate.ok()?;
            encoder.prove(gpu).is_ok().then_some(encoder)
        })
    }

    /// O da Microsoft.
    pub fn software(gpu: &Gpu, size: Size, quality: Quality) -> Result<Self> {
        let media = Media::open().ok_or(E_NOTIMPL)?;
        Self::with(gpu, media, system_encoder()?, false, size, quality)
    }

    /// O de uma placa.
    fn hardware(gpu: &Gpu, activate: IMFActivate, size: Size, quality: Quality) -> Result<Self> {
        // SAFETY: só cria o objeto.
        let transform = unsafe { activate.ActivateObject() }?;
        let new = Self::of_card(gpu, transform, size, quality);
        match new {
            Ok(mut new) => {
                new.activate = Some(activate);
                Ok(new)
            }
            Err(e) => {
                // SAFETY: desfaz a criação.
                let _ = unsafe { activate.ShutdownObject() };
                Err(e)
            }
        }
    }

    /// Um codificador que pode ler as imagens sem que elas saiam da placa.
    pub fn of_card(
        gpu: &Gpu,
        transform: IMFTransform,
        size: Size,
        quality: Quality,
    ) -> Result<Self> {
        let media = Media::open().ok_or(E_NOTIMPL)?;
        Self::with(gpu, media, transform, true, size, quality)
    }

    fn with(
        gpu: &Gpu,
        media: Media,
        transform: IMFTransform,
        is_of_card: bool,
        size: Size,
        quality: Quality,
    ) -> Result<Self> {
        let knobs: ICodecAPI = transform.cast()?;
        // SAFETY: chamadas em objetos vivos. O gerente da placa fica com o codificador enquanto ele quiser.
        let (events, takes_textures) = unsafe {
            let about = transform.GetAttributes();
            let says = |what| about.as_ref().is_ok_and(|a| a.GetUINT32(what) == Ok(1));
            if let (true, Ok(about)) = (says(&MF_TRANSFORM_ASYNC), &about) {
                about.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
            }
            let takes_textures = is_of_card && says(&MF_SA_D3D11_AWARE) && {
                let manager = media.manager(&gpu.device)?;
                let raw = manager.as_raw() as usize;
                transform
                    .ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, raw)
                    .is_ok()
            };
            let events = says(&MF_TRANSFORM_ASYNC).then(|| Events::of(&transform));
            (events.transpose()?, takes_textures)
        };
        let input = if takes_textures {
            Input::Texture
        } else {
            let length = size.0 * size.1 * 3 / 2;
            Input::Memory {
                staging: gpu.readable(size, DXGI_FORMAT_NV12)?,
                buffers: [media.memory(length)?, media.memory(length)?],
                next: 0,
            }
        };
        let encoder = Self {
            transform,
            knobs,
            events,
            input,
            output: None,
            packer: Packer::default(),
            has_header: false,
            size,
            rate: quality.rate.max(1),
            bitrate: quality.bitrate,
            began: Instant::now(),
            last: 0,
            is_of_card,
            activate: None,
            media,
        };
        encoder.configure()?;
        Ok(encoder)
    }

    /// Pede o formato combinado. O que um codificador não conhece fica como ele quiser: se fizer diferença, o
    /// ensaio acusa.
    fn configure(&self) -> Result<()> {
        let set = |what, value: VARIANT| {
            // SAFETY: a chamada só lê a chave e o valor.
            unsafe { self.knobs.SetValue(what, &value) }
        };
        let steady = eAVEncCommonRateControlMode_CBR.0 as u32;
        let _ = set(&CODECAPI_AVLowLatencyMode, true.into());
        let _ = set(&CODECAPI_AVEncCommonRateControlMode, steady.into());
        let _ = set(&CODECAPI_AVEncCommonMeanBitRate, self.bitrate.into());
        let _ = set(&CODECAPI_AVEncMPVDefaultBPictureCount, 0_u32.into());
        let _ = set(&CODECAPI_AVEncH264CABACEnable, true.into());
        let _ = FOREVER
            .iter()
            .any(|gop| set(&CODECAPI_AVEncMPVGOPSize, (*gop).into()).is_ok());
        let common = |subtype| -> Result<IMFMediaType> {
            let kind = self.media.media_type()?;
            // SAFETY: as chamadas só leem as chaves e os valores.
            unsafe {
                kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                kind.SetGUID(&MF_MT_SUBTYPE, subtype)?;
                kind.SetUINT64(&MF_MT_FRAME_SIZE, pair(self.size))?;
                kind.SetUINT64(&MF_MT_FRAME_RATE, pair((self.rate, 1)))?;
                kind.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair((1, 1)))?;
                let progressive = MFVideoInterlace_Progressive.0 as u32;
                kind.SetUINT32(&MF_MT_INTERLACE_MODE, progressive)?;
                kind.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
                kind.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
                kind.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
                kind.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
            }
            Ok(kind)
        };
        let output = common(&MFVideoFormat_H264)?;
        let input = common(&MFVideoFormat_NV12)?;
        // SAFETY: os tipos vivem até o fim das chamadas.
        unsafe {
            output.SetUINT32(&MF_MT_AVG_BITRATE, self.bitrate)?;
            output.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
            output.SetUINT32(&MF_MT_MPEG2_LEVEL, eAVEncH264VLevel4_2.0 as u32)?;
            self.transform.SetOutputType(0, &output, 0).or_else(|_| {
                // Há quem só aceite escolher o nível sozinho.
                output.DeleteItem(&MF_MT_MPEG2_LEVEL)?;
                self.transform.SetOutputType(0, &output, 0)
            })?;
            self.transform.SetInputType(0, &input, 0)?;
            self.transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            self.transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
        }
    }

    /// Muda a taxa a partir do próximo quadro, sem recomeçar. Um codificador que não aceita continua na
    /// anterior: quem limita o que sai é a vez que a conexão dá.
    pub fn tune(&mut self, bitrate: u32) {
        if bitrate != self.bitrate {
            self.bitrate = bitrate;
            // SAFETY: a chamada só lê a chave e o valor.
            let _ = unsafe {
                let value = bitrate.into();
                self.knobs
                    .SetValue(&CODECAPI_AVEncCommonMeanBitRate, &value)
            };
        }
    }

    /// Comprime uma imagem e devolve o quadro dela, com `true` se ele se decodifica sozinho.
    pub fn press(
        &mut self,
        gpu: &Gpu,
        image: &ID3D11Texture2D,
        key: bool,
    ) -> Result<(bool, Vec<u8>)> {
        let sample = self.load(gpu, image)?;
        if key {
            // SAFETY: a chamada só lê a chave e o valor.
            unsafe {
                self.knobs
                    .SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &1_u32.into())
            }?;
        }
        if let Some(events) = &mut self.events {
            events.wait(METransformNeedInput)?;
        }
        // SAFETY: a imagem vive até o codificador soltá-la.
        unsafe { self.transform.ProcessInput(0, &sample, 0) }?;
        // Ele pode avisar uma vez que o formato de saída mudou antes de entregar o quadro.
        for _ in 0..2 {
            if let Some(events) = &mut self.events {
                events.wait(METransformHaveOutput)?;
            }
            if let Some(bytes) = self.collect()? {
                return self.packer.pack(&bytes).map_err(|_| E_FAIL.into());
            }
        }
        Err(E_FAIL.into())
    }

    /// A imagem, na forma que o codificador recebe.
    fn load(&mut self, gpu: &Gpu, image: &ID3D11Texture2D) -> Result<IMFSample> {
        let (width, height) = (self.size.0 as usize, self.size.1 as usize);
        let buffer = match &mut self.input {
            Input::Texture => self.media.surface(image)?,
            Input::Memory {
                staging,
                buffers,
                next,
            } => {
                *next = (*next + 1) % buffers.len();
                let buffer = &buffers[*next];
                // SAFETY: as duas texturas têm o tamanho e o formato deste codificador.
                unsafe { gpu.context.CopyResource(&*staging, image) };
                let mapped = gpu.map(staging)?;
                // SAFETY: NV12 tem as linhas de luz e mais metade delas de cor.
                let rows = unsafe { mapped.rows(height * 3 / 2) };
                write(buffer, |to| {
                    for (to, from) in to
                        .chunks_exact_mut(width)
                        .zip(rows.chunks_exact(mapped.stride))
                    {
                        to.copy_from_slice(&from[..width]);
                    }
                })?;
                buffer.clone()
            }
        };
        let sample = self.media.sample()?;
        let now = (self.began.elapsed().as_nanos() / 100) as i64;
        self.last = now.max(self.last + 1);
        // SAFETY: a amostra guarda uma referência ao lugar.
        unsafe {
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(self.last)?;
            sample.SetSampleDuration(i64::from(10_000_000 / self.rate))?;
        }
        Ok(sample)
    }

    /// Recebe um quadro. `None` se antes dele o formato de saída mudou.
    fn collect(&mut self) -> Result<Option<Vec<u8>>> {
        // SAFETY: só chamadas ao codificador, com objetos vivos.
        unsafe {
            let info = self.transform.GetOutputStreamInfo(0)?;
            let place = match brings_samples(&info) {
                true => None,
                false => Some(self.place(info.cbSize)?),
            };
            match take(&self.transform, place) {
                Ok(sample) => {
                    if !std::mem::replace(&mut self.has_header, true) {
                        self.learn();
                    }
                    let buffer = sample.ConvertToContiguousBuffer()?;
                    read(&buffer, <[u8]>::to_vec).map(Some)
                }
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    let kind = self.transform.GetOutputAvailableType(0, 0)?;
                    self.transform.SetOutputType(0, &kind, 0)?;
                    Ok(None)
                }
                Err(e) => Err(e),
            }
        }
    }

    /// Onde o codificador escreve, quando ele não traz o lugar. É sempre o mesmo: cada quadro é copiado antes
    /// do próximo.
    fn place(&mut self, length: u32) -> Result<IMFSample> {
        if let Some(sample) = &self.output {
            // SAFETY: só pergunta. A amostra tem o lugar posto abaixo.
            let fits = unsafe { sample.GetBufferByIndex(0)?.GetMaxLength()? } >= length;
            if fits {
                return Ok(sample.clone());
            }
        }
        let sample = self.media.sample()?;
        // SAFETY: a amostra guarda uma referência ao lugar.
        unsafe { sample.AddBuffer(&self.media.memory(length)?) }?;
        self.output = Some(sample.clone());
        Ok(sample)
    }

    /// Guarda SPS e PPS que o codificador diz ao lado do vídeo. Se ele também os põe nos quadros, valem os de
    /// lá.
    fn learn(&mut self) {
        // SAFETY: a chamada só escreve no lugar dado, que tem o tamanho dito.
        let header = unsafe {
            self.transform.GetOutputCurrentType(0).and_then(|kind| {
                let length = kind.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER)?;
                let mut header = vec![0; length as usize];
                kind.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut header, None)?;
                Ok(header)
            })
        };
        if let Ok(header) = header {
            self.packer.learn(&header);
        }
    }

    #[cfg(test)]
    pub fn takes_textures(&self) -> bool {
        matches!(self.input, Input::Texture)
    }

    /// Nome que o sistema dá a ele, para as medidas.
    #[cfg(test)]
    pub fn name(&self) -> String {
        let Some(activate) = &self.activate else {
            return "o da Microsoft, no processador".into();
        };
        let (mut name, mut length) = ([0; 128], 0);
        // SAFETY: a chamada só escreve no lugar dado, que tem o tamanho dito.
        let _ = unsafe {
            activate.GetString(&MFT_FRIENDLY_NAME_Attribute, &mut name, Some(&mut length))
        };
        String::from_utf16_lossy(&name[..length as usize])
    }

    /// Comprime três quadros de ensaio e confere o que sai deles.
    pub fn prove(&mut self, gpu: &Gpu) -> Result<()> {
        let mut decoder = Decoder::software()?;
        for (number, key) in [(1, true), (2, false), (3, true)] {
            let image = gpu.filled(self.size, &proof::card(self.size, number))?;
            let (alone, frame) = self.press(gpu, &image, key)?;
            let picture = decoder.open(&frame)?;
            let good = picture.is_some_and(|picture| {
                (picture.width, picture.height) == self.size && proof::shows(&picture, number)
            });
            if alone != key || !good {
                return Err(E_FAIL.into());
            }
        }
        Ok(())
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: últimas chamadas ao codificador. O da placa só solta as threads e a memória dela assim.
        unsafe {
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            if let Ok(shutdown) = self.transform.cast::<IMFShutdown>() {
                let _ = shutdown.Shutdown();
            }
            if let Some(activate) = &self.activate {
                let _ = activate.ShutdownObject();
            }
        }
    }
}

/// O codificador da Microsoft, que todo Windows com Media Foundation tem.
pub fn system_encoder() -> Result<IMFTransform> {
    // SAFETY: só cria o objeto.
    unsafe { CoCreateInstance(&CMSH264EncoderMFT, None, CLSCTX_INPROC_SERVER) }
}

/// Avisos de um codificador da placa: quando ele quer uma imagem e quando tem um quadro.
struct Events {
    heard: Receiver<MF_EVENT_TYPE>,
    /// Avisos que ainda não serviram: de imagem pedida e de quadro pronto.
    waiting: [usize; 2],
}

impl Events {
    fn of(transform: &IMFTransform) -> Result<Self> {
        let generator: IMFMediaEventGenerator = transform.cast()?;
        let (tell, heard) = channel();
        let ear: IMFAsyncCallback = Ear {
            generator: Agile(generator.clone()),
            tell,
        }
        .into();
        // SAFETY: o codificador guarda uma referência a quem escuta até o próximo aviso, ou até se encerrar.
        unsafe { generator.BeginGetEvent(&ear, None) }?;
        Ok(Self {
            heard,
            waiting: [0; 2],
        })
    }

    /// Espera um aviso, e o gasta.
    fn wait(&mut self, wanted: MF_EVENT_TYPE) -> Result<()> {
        let until = Instant::now() + PATIENCE;
        let place = usize::from(wanted == METransformHaveOutput);
        while self.waiting[place] == 0 {
            let left = until.saturating_duration_since(Instant::now());
            let kind = self.heard.recv_timeout(left).map_err(|_| E_ABORT)?;
            if kind == METransformNeedInput {
                self.waiting[0] += 1;
            } else if kind == METransformHaveOutput {
                self.waiting[1] += 1;
            } else if kind == MEError {
                return Err(E_FAIL.into());
            }
        }
        self.waiting[place] -= 1;
        Ok(())
    }
}

/// Recebe os avisos em uma thread do sistema.
#[implement(IMFAsyncCallback)]
struct Ear {
    generator: Agile<IMFMediaEventGenerator>,
    tell: Sender<MF_EVENT_TYPE>,
}

impl IMFAsyncCallback_Impl for Ear_Impl {
    fn GetParameters(&self, _: *mut u32, _: *mut u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Invoke(&self, result: Ref<IMFAsyncResult>) -> Result<()> {
        // SAFETY: o resultado é o do pedido feito a este mesmo codificador.
        unsafe {
            let generator = &self.generator.0;
            let event = generator.EndGetEvent(result.as_ref())?;
            let kind = MF_EVENT_TYPE(event.GetType()? as i32);
            if self.tell.send(kind).is_err() {
                // Ninguém mais escuta.
                return Ok(());
            }
            let again: IMFAsyncCallback = self.to_interface();
            generator.BeginGetEvent(&again, None)
        }
    }
}

#[test]
fn o_erro_do_codificador_vence_um_aviso_de_quadro_posterior() {
    let (tell, heard) = channel();
    tell.send(MEError).unwrap();
    tell.send(METransformHaveOutput).unwrap();
    let mut events = Events {
        heard,
        waiting: [0; 2],
    };
    let error = events.wait(METransformHaveOutput).unwrap_err();
    assert_eq!(error.code(), E_FAIL);
}

#[test]
fn o_codificador_mudo_tem_prazo() {
    let (_tell, heard) = channel();
    let mut events = Events {
        heard,
        waiting: [0; 2],
    };
    let start = Instant::now();
    assert_eq!(
        events.wait(METransformHaveOutput).unwrap_err().code(),
        E_ABORT
    );
    assert!(start.elapsed() >= PATIENCE);
}
