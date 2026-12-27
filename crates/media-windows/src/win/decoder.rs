//! O decodificador de H.264 do Windows. Entra um quadro, sai a imagem dele.

use std::ptr::null_mut;
use std::sync::{Arc, Mutex, PoisonError};

use kkvm_media::{Colors, Layout, Picture, Plane, Planes};
use windows::Win32::Foundation::{E_FAIL, E_NOTIMPL};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_DECODER_PROFILE_H264_VLD_NOFGT, D3D11_TEXTURE2D_DESC, ID3D11Texture2D, ID3D11VideoDevice,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::{Interface, Result};

use super::gpu::{Gpu, Mapped};
use super::media::{Agile, Media, brings_samples, take};
use crate::annexb;
use crate::sps::Sps;

/// Lugares guardados para as próximas imagens. Quem assiste segura uma ou duas de cada vez.
const SPARE: usize = 4;

/// Um decodificador aberto.
pub struct Decoder {
    transform: IMFTransform,
    /// A placa que abre os quadros, se não é o processador.
    gpu: Option<Gpu>,
    shape: Shape,
    shelf: Arc<Shelf>,
    /// Cores ditas pelo último cabeçalho. Sem elas ainda não veio nenhum.
    colors: Option<Colors>,
    /// Número do último quadro, que volta na imagem dele.
    count: i64,
    // Some por último: desliga a Media Foundation.
    media: Media,
}

/// Onde a imagem fica dentro do que o decodificador escreve.
#[derive(Clone, Copy, Default, PartialEq)]
struct Shape {
    /// Bytes de uma linha até a outra, e linhas de luz, com as sobras.
    stride: usize,
    rows: usize,
    left: usize,
    top: usize,
    width: u32,
    height: u32,
}

impl Decoder {
    #[cfg(test)]
    pub(super) fn spares(&self) -> usize {
        self.shelf
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// Na placa. Falha se ela não abre H.264.
    pub fn hardware(gpu: Gpu) -> Result<Self> {
        // Sem esta pergunta o decodificador da Microsoft recusa a placa e trava no quadro seguinte.
        let video: ID3D11VideoDevice = gpu.device.cast()?;
        let profile = &D3D11_DECODER_PROFILE_H264_VLD_NOFGT;
        // SAFETY: só pergunta.
        let opens = unsafe { video.CheckVideoDecoderFormat(profile, DXGI_FORMAT_NV12) }?;
        if !opens.as_bool() {
            return Err(E_FAIL.into());
        }
        Self::with(Some(gpu))
    }

    /// No processador.
    pub fn software() -> Result<Self> {
        Self::with(None)
    }

    fn with(gpu: Option<Gpu>) -> Result<Self> {
        let media = Media::open().ok_or(E_NOTIMPL)?;
        // SAFETY: chamadas em um objeto recém-criado, com valores que vivem até o fim delas. O gerente da
        // placa fica com o decodificador.
        let transform = unsafe {
            let new: IMFTransform =
                CoCreateInstance(&CMSH264DecoderMFT, None, CLSCTX_INPROC_SERVER)?;
            // Sem isto as imagens só começam a sair depois de quase vinte quadros. O tipo tem de ser este:
            // com um booleano o pedido é recusado.
            let now = 1_u32.into();
            new.cast::<ICodecAPI>()?
                .SetValue(&CODECAPI_AVLowLatencyMode, &now)?;
            if let Some(gpu) = &gpu {
                let manager = media.manager(&gpu.device)?;
                new.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)?;
            }
            let kind = media.media_type()?;
            kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            kind.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            new.SetInputType(0, &kind, 0)?;
            choose_output(&new)?;
            new.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            new.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            new
        };
        Ok(Self {
            transform,
            gpu,
            shape: Shape::default(),
            shelf: Arc::default(),
            colors: None,
            count: 0,
            media,
        })
    }

    #[cfg(test)]
    pub fn is_hardware(&self) -> bool {
        self.gpu.is_some()
    }

    #[cfg(test)]
    pub fn hurt(&self) {
        // SAFETY: tira o formato de entrada, sem o qual nada mais é aceito.
        unsafe { self.transform.SetInputType(0, None, 0) }.expect("sem formato");
    }

    /// Abre um quadro. `None` se ele não se entende, sozinho ou por faltar um anterior.
    ///
    /// Uma falha é do decodificador, que não serve mais.
    pub fn open(&mut self, bytes: &[u8]) -> Result<Option<Picture>> {
        if let Some(header) = annexb::header(bytes) {
            // Um tamanho fora do combinado nem chega ao decodificador, que reservaria memória para ele.
            let Some(sps) = Sps::parse(header).filter(|sps| !sps.is_too_large()) else {
                return Ok(None);
            };
            self.colors = Some(sps.colors());
        }
        let Some(colors) = self.colors else {
            return Ok(None);
        };
        self.count += 1;
        let sample = self.media.sample()?;
        // SAFETY: a amostra guarda uma referência ao lugar, que já tem os bytes.
        unsafe {
            sample.AddBuffer(&self.media.filled(bytes)?)?;
            sample.SetSampleTime(self.count)?;
            self.transform.ProcessInput(0, &sample, 0)?;
        }
        loop {
            // SAFETY: só chamadas ao decodificador, com objetos vivos.
            let sample = unsafe {
                let info = self.transform.GetOutputStreamInfo(0)?;
                let place = match brings_samples(&info) {
                    true => None,
                    false => Some(self.place(info.cbSize)?),
                };
                match take(&self.transform, place) {
                    Ok(sample) => sample,
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                        self.shape = choose_output(&self.transform)?;
                        self.shelf = Arc::default();
                        continue;
                    }
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                    Err(e) => return Err(e),
                }
            };
            // SAFETY: só pergunta.
            let (count, is_broken) = unsafe {
                let broken = sample.GetUINT32(&MFSampleExtension_FrameCorruption);
                (
                    sample.GetSampleTime()?,
                    broken.is_ok_and(|value| value != 0),
                )
            };
            // Uma imagem atrasada é de outro quadro, e não pode passar pela deste.
            if count == self.count {
                let picture = (!is_broken).then(|| self.lend(&sample, colors));
                return picture.transpose();
            }
        }
    }

    /// Um lugar para o decodificador escrever.
    fn place(&self, length: u32) -> Result<IMFSample> {
        let buffer = match self.shelf.take() {
            Some(Spare::Buffer(buffer)) => buffer.0,
            _ => self.media.memory(length)?,
        };
        let sample = self.media.sample()?;
        // SAFETY: a amostra guarda uma referência ao lugar. Um que volta ainda se diz cheio, e o decodificador
        // só escreve onde há espaço.
        unsafe {
            buffer.SetCurrentLength(0)?;
            sample.AddBuffer(&buffer)?;
        }
        Ok(sample)
    }

    /// A imagem, sem copiá-la além do que a placa exige.
    fn lend(&self, sample: &IMFSample, colors: Colors) -> Result<Picture> {
        // SAFETY: só pergunta.
        let buffer = unsafe { sample.GetBufferByIndex(0) }?;
        let (memory, stride, rows) = match &self.gpu {
            Some(gpu) => {
                let (mapped, rows) = self.bring(gpu, &buffer)?;
                let stride = mapped.stride;
                (Memory::Texture(mapped), stride, rows)
            }
            None => {
                let (mut data, mut length) = (null_mut(), 0);
                // SAFETY: a chamada só escreve o endereço e o tamanho. `Lent` desfaz o empréstimo.
                unsafe { buffer.Lock(&mut data, None, Some(&mut length)) }?;
                let memory = Memory::Buffer {
                    buffer: Agile(buffer),
                    data,
                    length: length as usize,
                };
                (memory, self.shape.stride, self.shape.rows)
            }
        };
        let shape = Shape {
            stride,
            rows,
            ..self.shape
        };
        let lent = Lent {
            memory: Some(memory),
            shape,
            shelf: self.shelf.clone(),
        };
        if !shape.is_sound() || lent.bytes().len() < stride * (rows + rows / 2) {
            return Err(E_FAIL.into());
        }
        Ok(Picture {
            width: shape.width,
            height: shape.height,
            layout: Layout::Nv12,
            colors,
            planes: Arc::new(lent),
        })
    }

    /// Traz para a memória comum a imagem que a placa abriu. É a única cópia.
    fn bring(&self, gpu: &Gpu, buffer: &IMFMediaBuffer) -> Result<(Mapped, usize)> {
        let source: IMFDXGIBuffer = buffer.cast()?;
        let mut raw = null_mut();
        let mut about = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: a chamada devolve uma textura com uma referência que passa a ser nossa.
        let (texture, index) = unsafe {
            source.GetResource(&ID3D11Texture2D::IID, &mut raw)?;
            let texture = ID3D11Texture2D::from_raw(raw);
            texture.GetDesc(&mut about);
            (texture, source.GetSubresourceIndex()?)
        };
        let target = match self.shelf.take() {
            Some(Spare::Texture(target)) => target,
            _ => gpu.readable((about.Width, about.Height), about.Format)?,
        };
        // SAFETY: a camada existe na textura de origem, e as duas têm o mesmo tamanho e formato.
        unsafe {
            gpu.context
                .CopySubresourceRegion(&target, 0, 0, 0, 0, &texture, index, None);
        }
        let mapped = gpu.map(&target)?;
        gpu.check()?;
        Ok((mapped, about.Height as usize))
    }
}

/// Escolhe NV12 e diz como a imagem fica nele.
fn choose_output(transform: &IMFTransform) -> Result<Shape> {
    for index in 0.. {
        // SAFETY: chamadas que só leem e escrevem valores nossos. A estrutura aceita quaisquer bytes.
        unsafe {
            let kind = transform.GetOutputAvailableType(0, index)?;
            if kind.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_NV12 {
                continue;
            }
            transform.SetOutputType(0, &kind, 0)?;
            let size = kind.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
            let (width, height) = ((size >> 32) as u32, size as u32);
            let mut area = MFVideoArea::default();
            let raw = std::slice::from_raw_parts_mut(
                (&raw mut area).cast::<u8>(),
                size_of::<MFVideoArea>(),
            );
            // Sem o recorte, a imagem é o quadro inteiro.
            if kind
                .GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, raw, None)
                .is_err()
            {
                (area.Area.cx, area.Area.cy) = (width as i32, height as i32);
            }
            return Ok(Shape {
                stride: kind.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(width) as usize,
                rows: height as usize,
                left: area.OffsetX.value.max(0) as usize,
                top: area.OffsetY.value.max(0) as usize,
                width: area.Area.cx.max(0) as u32,
                height: area.Area.cy.max(0) as u32,
            });
        }
    }
    Err(E_FAIL.into())
}

impl Shape {
    /// Se a imagem cabe onde o decodificador diz que ela está.
    fn is_sound(&self) -> bool {
        let (width, height) = (self.width as usize, self.height as usize);
        width > 0
            && height > 0
            && self.left + width <= self.stride
            && self.top + height <= self.rows
            && self.rows.is_multiple_of(2)
    }
}

/// Uma imagem que continua onde o decodificador a escreveu, até ser descartada.
struct Lent {
    /// Some só no fim.
    memory: Option<Memory>,
    shape: Shape,
    shelf: Arc<Shelf>,
}

enum Memory {
    Buffer {
        buffer: Agile<IMFMediaBuffer>,
        data: *const u8,
        length: usize,
    },
    Texture(Mapped),
}

// SAFETY: o endereço é de memória comum, só lida, e vale em qualquer thread até o `Unlock`, no fim.
unsafe impl Send for Memory {}
// SAFETY: idem.
unsafe impl Sync for Memory {}

impl Lent {
    fn bytes(&self) -> &[u8] {
        match &self.memory {
            Some(Memory::Buffer { data, length, .. }) => {
                // SAFETY: o lugar tem este tamanho e continua emprestado enquanto `self` existe.
                unsafe { std::slice::from_raw_parts(*data, *length) }
            }
            Some(Memory::Texture(mapped)) => {
                // SAFETY: `rows` é a altura da textura, e em NV12 há mais metade dela de cor.
                unsafe { mapped.rows(self.shape.rows * 3 / 2) }
            }
            None => &[],
        }
    }
}

impl Planes for Lent {
    fn plane(&self, index: usize) -> Plane<'_> {
        let Shape {
            stride,
            rows,
            left,
            top,
            ..
        } = self.shape;
        // A cor tem metade das linhas, e um par de bytes para cada dois pixels.
        let start = match index {
            0 => top * stride + left,
            _ => (rows + top / 2) * stride + left / 2 * 2,
        };
        let end = if index == 0 {
            rows * stride
        } else {
            self.bytes().len()
        };
        Plane {
            bytes: &self.bytes()[start..end],
            stride,
        }
    }
}

impl Drop for Lent {
    fn drop(&mut self) {
        match self.memory.take() {
            Some(Memory::Buffer { buffer, .. }) => {
                // SAFETY: desfaz o empréstimo feito em `lend`. Ninguém mais tem o endereço.
                if unsafe { buffer.0.Unlock() }.is_ok() {
                    self.shelf.put(Spare::Buffer(buffer));
                }
            }
            Some(Memory::Texture(mapped)) => {
                let texture = mapped.texture.clone();
                drop(mapped);
                self.shelf.put(Spare::Texture(texture));
            }
            None => {}
        }
    }
}

/// Lugares prontos para outra imagem do mesmo tamanho. Pedir memória nova a cada quadro custaria mais do que
/// abri-lo.
#[derive(Default)]
struct Shelf(Mutex<Vec<Spare>>);

enum Spare {
    Buffer(Agile<IMFMediaBuffer>),
    Texture(ID3D11Texture2D),
}

impl Shelf {
    fn take(&self) -> Option<Spare> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).pop()
    }

    fn put(&self, spare: Spare) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if all.len() < SPARE {
            all.push(spare);
        }
    }
}
