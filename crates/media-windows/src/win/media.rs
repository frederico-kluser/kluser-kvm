//! A Media Foundation, que comprime e abre vídeo.
//!
//! As edições N do Windows vêm sem ela. Um programa ligado a ela do jeito comum nem abriria ali. Carregada só
//! quando alguém usa a imagem, o programa abre e apenas fica sem imagem.

use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::ptr::null_mut;
use std::sync::OnceLock;

use windows::Win32::Foundation::{E_POINTER, LUID};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};
use windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer, IMFActivate, IMFAttributes, IMFDXGIDeviceManager, IMFMediaBuffer, IMFMediaType,
    IMFSample, IMFTransform, MF_VERSION, MFMediaType_Video, MFSTARTUP_LITE,
    MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_ADAPTER_LUID, MFT_ENUM_FLAG, MFT_ENUM_FLAG_HARDWARE,
    MFT_ENUM_FLAG_SORTANDFILTER, MFT_OUTPUT_DATA_BUFFER, MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES,
    MFT_OUTPUT_STREAM_INFO, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MFT_REGISTER_TYPE_INFO,
    MFVideoFormat_H264, MFVideoFormat_NV12,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::core::{BOOL, GUID, HRESULT, Interface, Result, s, w};

use super::library::{address, made, start_com};

type Make = unsafe extern "system" fn(*mut *mut c_void) -> HRESULT;
type Find = unsafe extern "system" fn(
    GUID,
    u32,
    *const MFT_REGISTER_TYPE_INFO,
    *const MFT_REGISTER_TYPE_INFO,
    *mut c_void,
    *mut *mut *mut c_void,
    *mut u32,
) -> HRESULT;

/// Funções da `mfplat.dll`.
struct Library {
    startup: unsafe extern "system" fn(u32, u32) -> HRESULT,
    shutdown: unsafe extern "system" fn() -> HRESULT,
    sample: Make,
    media_type: Make,
    attributes: unsafe extern "system" fn(*mut *mut c_void, u32) -> HRESULT,
    memory: unsafe extern "system" fn(u32, *mut *mut c_void) -> HRESULT,
    surface:
        unsafe extern "system" fn(*const GUID, *mut c_void, u32, BOOL, *mut *mut c_void) -> HRESULT,
    manager: unsafe extern "system" fn(*mut u32, *mut *mut c_void) -> HRESULT,
    find: Find,
}

impl Library {
    fn load() -> Option<Self> {
        let find = |name| address(w!("mfplat.dll"), name);
        // SAFETY: cada tipo é o da função de mesmo nome na documentação.
        unsafe {
            Some(Self {
                startup: std::mem::transmute(find(s!("MFStartup"))?),
                shutdown: std::mem::transmute(find(s!("MFShutdown"))?),
                sample: std::mem::transmute(find(s!("MFCreateSample"))?),
                media_type: std::mem::transmute(find(s!("MFCreateMediaType"))?),
                attributes: std::mem::transmute(find(s!("MFCreateAttributes"))?),
                memory: std::mem::transmute(find(s!("MFCreateMemoryBuffer"))?),
                surface: std::mem::transmute(find(s!("MFCreateDXGISurfaceBuffer"))?),
                manager: std::mem::transmute(find(s!("MFCreateDXGIDeviceManager"))?),
                find: std::mem::transmute(find(s!("MFTEnum2"))?),
            })
        }
    }
}

/// A Media Foundation em uso. Ela se desliga quando a última destas some.
pub struct Media(&'static Library);

impl Media {
    /// `None` se este Windows não a tem. Liga também o COM, de que os objetos dela precisam.
    pub fn open() -> Option<Self> {
        static LIBRARY: OnceLock<Option<Library>> = OnceLock::new();
        let library = LIBRARY.get_or_init(Library::load).as_ref()?;
        if !start_com() {
            return None;
        }
        // SAFETY: cada partida tem uma parada, no `drop`.
        unsafe { (library.startup)(MF_VERSION, MFSTARTUP_LITE) }
            .is_ok()
            .then_some(Self(library))
    }

    pub fn sample(&self) -> Result<IMFSample> {
        // SAFETY: a função devolve o objeto que o nome dela diz.
        unsafe { made(|out| (self.0.sample)(out)) }
    }

    pub fn media_type(&self) -> Result<IMFMediaType> {
        // SAFETY: idem.
        unsafe { made(|out| (self.0.media_type)(out)) }
    }

    /// Um lugar na memória comum.
    pub fn memory(&self, length: u32) -> Result<IMFMediaBuffer> {
        // SAFETY: idem.
        unsafe { made(|out| (self.0.memory)(length, out)) }
    }

    /// O mesmo, já com `bytes`.
    pub fn filled(&self, bytes: &[u8]) -> Result<IMFMediaBuffer> {
        let buffer = self.memory(bytes.len() as u32)?;
        write(&buffer, |to| to.copy_from_slice(bytes))?;
        Ok(buffer)
    }

    /// Uma textura, sem copiá-la.
    pub fn surface(&self, texture: &ID3D11Texture2D) -> Result<IMFMediaBuffer> {
        // SAFETY: idem. A textura está viva, e o que volta guarda uma referência a ela.
        unsafe {
            let buffer: IMFMediaBuffer = made(|out| {
                (self.0.surface)(
                    &ID3D11Texture2D::IID,
                    texture.as_raw(),
                    0,
                    false.into(),
                    out,
                )
            })?;
            buffer.SetCurrentLength(buffer.cast::<IMF2DBuffer>()?.GetContiguousLength()?)?;
            Ok(buffer)
        }
    }

    /// Como a placa é entregue a codificadores e decodificadores.
    pub fn manager(&self, device: &ID3D11Device) -> Result<IMFDXGIDeviceManager> {
        let mut token = 0;
        // SAFETY: idem. O número só é escrito, e o gerente guarda uma referência à placa.
        unsafe {
            let manager: IMFDXGIDeviceManager = made(|out| (self.0.manager)(&mut token, out))?;
            manager.ResetDevice(device, token)?;
            Ok(manager)
        }
    }

    /// Codificadores de H.264 desta placa, do preferido ao último.
    pub fn hardware_encoders(&self, adapter: LUID) -> Vec<IMFActivate> {
        self.find_encoders(adapter).unwrap_or_default()
    }

    fn find_encoders(&self, adapter: LUID) -> Result<Vec<IMFActivate>> {
        let mut luid = [0; 8];
        luid[..4].copy_from_slice(&adapter.LowPart.to_le_bytes());
        luid[4..].copy_from_slice(&adapter.HighPart.to_le_bytes());
        let [from, to] =
            [MFVideoFormat_NV12, MFVideoFormat_H264].map(|subtype| MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Video,
                guidSubtype: subtype,
            });
        let MFT_ENUM_FLAG(flags) = MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER;
        let (mut list, mut count) = (null_mut::<*mut c_void>(), 0);
        // SAFETY: os tipos e a placa pedida vivem até o fim da chamada. A lista volta com uma referência em
        // cada posição, que passa a ser nossa, e só a lista é liberada.
        unsafe {
            let which: IMFAttributes = made(|out| (self.0.attributes)(out, 1))?;
            which.SetBlob(&MFT_ENUM_ADAPTER_LUID, &luid)?;
            (self.0.find)(
                MFT_CATEGORY_VIDEO_ENCODER,
                flags as u32,
                &from,
                &to,
                which.as_raw(),
                &mut list,
                &mut count,
            )
            .ok()?;
            if list.is_null() {
                return Ok(Vec::new());
            }
            let found = (0..count as usize)
                .map(|n| *list.add(n))
                .filter(|raw| !raw.is_null())
                .map(|raw| IMFActivate::from_raw(raw))
                .collect();
            CoTaskMemFree(Some(list.cast_const().cast()));
            Ok(found)
        }
    }
}

impl Drop for Media {
    fn drop(&mut self) {
        // SAFETY: desfaz a partida feita em `open`.
        let _ = unsafe { (self.0.shutdown)() };
    }
}

/// Escreve em um lugar inteiro, que passa a contar como cheio.
pub fn write<R>(buffer: &IMFMediaBuffer, fill: impl FnOnce(&mut [u8]) -> R) -> Result<R> {
    let (mut data, mut most) = (null_mut(), 0);
    // SAFETY: o lugar fica emprestado, com o tamanho que ele mesmo diz, até o `Unlock`.
    unsafe {
        buffer.Lock(&mut data, Some(&mut most), None)?;
        let result = fill(std::slice::from_raw_parts_mut(data, most as usize));
        buffer.Unlock()?;
        buffer.SetCurrentLength(most)?;
        Ok(result)
    }
}

/// Lê a parte usada de um lugar.
pub fn read<R>(buffer: &IMFMediaBuffer, look: impl FnOnce(&[u8]) -> R) -> Result<R> {
    let (mut data, mut used) = (null_mut(), 0);
    // SAFETY: o lugar fica emprestado, com o tamanho que ele mesmo diz, até o `Unlock`.
    unsafe {
        buffer.Lock(&mut data, None, Some(&mut used))?;
        let result = look(std::slice::from_raw_parts(data, used as usize));
        buffer.Unlock()?;
        Ok(result)
    }
}

/// Um valor de dois números de 32 bits, como a Media Foundation guarda tamanhos e razões.
pub const fn pair((first, second): (u32, u32)) -> u64 {
    (first as u64) << 32 | second as u64
}

/// Se quem comprime ou abre traz o lugar da saída, em vez de escrever em um nosso.
pub fn brings_samples(info: &MFT_OUTPUT_STREAM_INFO) -> bool {
    let brings = MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0;
    info.dwFlags & brings as u32 != 0
}

/// Recebe uma saída, escrita em `place` se ele foi dado.
pub fn take(from: &IMFTransform, place: Option<IMFSample>) -> Result<IMFSample> {
    let mut out = [MFT_OUTPUT_DATA_BUFFER {
        dwStreamID: 0,
        pSample: ManuallyDrop::new(place),
        dwStatus: 0,
        pEvents: ManuallyDrop::new(None),
    }];
    let mut status = 0;
    // SAFETY: a chamada pode trocar a amostra e trazer avisos. O que ficar aqui é nosso, e é descartado uma
    // única vez, logo abaixo.
    let done = unsafe { from.ProcessOutput(0, &mut out, &mut status) };
    let [out] = out;
    let sample = ManuallyDrop::into_inner(out.pSample);
    drop(ManuallyDrop::into_inner(out.pEvents));
    done?;
    sample.ok_or_else(|| E_POINTER.into())
}

/// Um objeto da Media Foundation que muda de thread. Eles são feitos para isso, mas o tipo não o diz.
#[derive(Clone)]
pub struct Agile<T>(pub T);

// SAFETY: só guarda objetos da Media Foundation, que aceitam chamadas de qualquer thread.
unsafe impl<T> Send for Agile<T> {}
// SAFETY: idem.
unsafe impl<T> Sync for Agile<T> {}
