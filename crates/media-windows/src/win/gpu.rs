//! A placa de vídeo.

use windows::Win32::Foundation::{E_INVALIDARG, E_POINTER, HMODULE, LUID};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_FLAG, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BIND_VIDEO_ENCODER, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_FORMAT_SUPPORT_RENDER_TARGET, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
    ID3D11Texture2D,
};
#[cfg(test)]
use windows::Win32::Graphics::Direct3D11::{D3D11_QUERY_DESC, D3D11_QUERY_EVENT};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice};
#[cfg(test)]
use windows::core::BOOL;
use windows::core::{Error, Interface, Result};

/// Largura e altura, em pixels.
pub type Size = (u32, u32);

/// Uma placa em uso, ou o processador no lugar dela (WARP).
pub struct Gpu {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    guard: ID3D11Multithread,
    /// Qual placa é, para achar o codificador dela.
    pub adapter: LUID,
    /// Não há placa: tudo roda no processador.
    pub is_software: bool,
}

impl Gpu {
    pub fn open() -> Result<Self> {
        let plain = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
        // Uma placa sem vídeo ainda desenha, e o processador faz o resto.
        let ways = [
            (
                D3D_DRIVER_TYPE_HARDWARE,
                plain | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            ),
            (D3D_DRIVER_TYPE_HARDWARE, plain),
            (D3D_DRIVER_TYPE_WARP, plain),
        ];
        let mut failure = Error::from(E_POINTER);
        for (kind, flags) in ways {
            let (mut device, mut context) = (None, None);
            // SAFETY: a chamada só escreve os dois objetos.
            let opened = unsafe {
                D3D11CreateDevice(
                    None,
                    kind,
                    HMODULE::default(),
                    flags,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
            };
            match (opened, device, context) {
                // Uma placa muito antiga não desenha no formato do vídeo, e o processador sim.
                (Ok(()), Some(device), Some(context)) if draws_video(&device) => {
                    return Self::with(device, context);
                }
                (Err(error), ..) => failure = error,
                _ => {}
            }
        }
        Err(failure)
    }

    pub fn with(device: ID3D11Device, context: ID3D11DeviceContext) -> Result<Self> {
        let guard: ID3D11Multithread = device.cast()?;
        // SAFETY: chamadas sem ponteiros nossos, em objetos vivos.
        let about = unsafe {
            // A captura e os codificadores usam a mesma placa em outras threads.
            let _ = guard.SetMultithreadProtected(true);
            let adapter = device.cast::<IDXGIDevice>()?.GetAdapter()?;
            adapter.cast::<IDXGIAdapter1>()?.GetDesc1()?
        };
        Ok(Self {
            device,
            context,
            guard,
            adapter: about.AdapterLuid,
            is_software: about.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0,
        })
    }

    /// Falha se a placa caiu ou foi trocada. É preciso perguntar: o resto continua dando certo, com imagens que já
    /// não são da tela.
    pub fn check(&self) -> Result<()> {
        // SAFETY: só pergunta.
        unsafe { self.device.GetDeviceRemovedReason() }
    }

    /// Faz uma sequência de comandos sem os de outra thread no meio.
    pub fn alone<R>(&self, commands: impl FnOnce(&ID3D11DeviceContext) -> R) -> R {
        struct Turn<'a>(&'a ID3D11Multithread);
        impl Drop for Turn<'_> {
            fn drop(&mut self) {
                // SAFETY: desfaz a entrada abaixo, na mesma thread.
                unsafe { self.0.Leave() };
            }
        }
        // SAFETY: cada entrada tem uma saída, no `drop`.
        unsafe { self.guard.Enter() };
        let _turn = Turn(&self.guard);
        commands(&self.context)
    }

    /// Espera a placa acabar o que foi pedido.
    #[cfg(test)]
    pub fn finish(&self) {
        let about = D3D11_QUERY_DESC {
            Query: D3D11_QUERY_EVENT,
            MiscFlags: 0,
        };
        // SAFETY: a pergunta é criada, feita e respondida aqui.
        self.alone(|context| unsafe {
            let mut query = None;
            self.device
                .CreateQuery(&about, Some(&mut query))
                .expect("pergunta");
            let query = query.expect("pergunta");
            context.End(&query);
            let mut done = BOOL(0);
            while !done.as_bool() {
                let size = size_of::<BOOL>() as u32;
                let place = Some((&raw mut done).cast());
                let _ = context.GetData(&query, place, size, 0);
            }
        });
    }

    /// Uma textura na placa. `data` são os bytes iniciais e o tamanho de uma linha deles.
    pub fn texture(
        &self,
        size: Size,
        format: DXGI_FORMAT,
        bind: D3D11_BIND_FLAG,
        data: Option<(&[u8], u32)>,
    ) -> Result<ID3D11Texture2D> {
        let description = D3D11_TEXTURE2D_DESC {
            BindFlags: bind.0 as u32,
            ..flat(size, format)
        };
        self.create(&description, data)
    }

    /// Uma imagem em NV12, onde a placa desenha e de onde o codificador dela lê.
    pub fn frame(&self, size: Size) -> Result<ID3D11Texture2D> {
        let make = |bind| self.texture(size, DXGI_FORMAT_NV12, bind, None);
        // Sem codificador, a placa recusa o pedido de um.
        make(D3D11_BIND_RENDER_TARGET | D3D11_BIND_VIDEO_ENCODER)
            .or_else(|_| make(D3D11_BIND_RENDER_TARGET))
    }

    /// A mesma, com estas linhas de luz e de cor, sem sobras.
    pub fn filled(&self, size: Size, bytes: &[u8]) -> Result<ID3D11Texture2D> {
        let data = Some((bytes, size.0));
        let plain = self.texture(size, DXGI_FORMAT_NV12, D3D11_BIND_SHADER_RESOURCE, data)?;
        let frame = self.frame(size)?;
        // SAFETY: as duas têm o mesmo tamanho e formato.
        unsafe { self.context.CopyResource(&frame, &plain) };
        Ok(frame)
    }

    /// Uma textura que o processador lê, com [`Self::map`].
    pub fn readable(&self, size: Size, format: DXGI_FORMAT) -> Result<ID3D11Texture2D> {
        let description = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..flat(size, format)
        };
        self.create(&description, None)
    }

    fn create(
        &self,
        description: &D3D11_TEXTURE2D_DESC,
        data: Option<(&[u8], u32)>,
    ) -> Result<ID3D11Texture2D> {
        // Em NV12 a cor vem depois da luz, com metade das linhas.
        let rows = match description.Format {
            DXGI_FORMAT_NV12 => description.Height * 3 / 2,
            _ => description.Height,
        };
        if data.is_some_and(|(bytes, stride)| bytes.len() < stride as usize * rows as usize) {
            return Err(E_INVALIDARG.into());
        }
        let data = data.map(|(bytes, stride)| D3D11_SUBRESOURCE_DATA {
            pSysMem: bytes.as_ptr().cast(),
            SysMemPitch: stride,
            SysMemSlicePitch: 0,
        });
        let mut texture = None;
        // SAFETY: os dados têm todas as linhas, como se conferiu, e vivem até o fim da chamada.
        unsafe {
            let data = data.as_ref().map(std::ptr::from_ref);
            self.device
                .CreateTexture2D(description, data, Some(&mut texture))
        }?;
        texture.ok_or_else(|| E_POINTER.into())
    }

    /// Mostra ao processador uma textura feita por [`Self::readable`], depois de a placa acabar com ela.
    pub fn map(&self, texture: &ID3D11Texture2D) -> Result<Mapped> {
        let mut place = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: a chamada só escreve `place`, e `Mapped` desfaz o empréstimo.
        unsafe {
            self.context
                .Map(texture, 0, D3D11_MAP_READ, 0, Some(&mut place))
        }?;
        Ok(Mapped {
            context: self.context.clone(),
            texture: texture.clone(),
            data: place.pData.cast_const().cast(),
            stride: place.RowPitch as usize,
        })
    }
}

fn draws_video(device: &ID3D11Device) -> bool {
    let wanted = D3D11_FORMAT_SUPPORT_RENDER_TARGET.0 as u32;
    // SAFETY: só pergunta.
    let support = unsafe { device.CheckFormatSupport(DXGI_FORMAT_NV12) };
    support.is_ok_and(|support| support & wanted != 0)
}

/// Uma textura simples, de uma camada só.
fn flat((width, height): Size, format: DXGI_FORMAT) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        ..Default::default()
    }
}

/// O conteúdo de uma textura, à vista do processador até isto ser descartado.
pub struct Mapped {
    context: ID3D11DeviceContext,
    pub texture: ID3D11Texture2D,
    data: *const u8,
    /// Bytes de uma linha até a outra.
    pub stride: usize,
}

// SAFETY: o endereço é de memória comum, só lida, e vale em qualquer thread enquanto isto existe. O contexto
// aceita chamadas de várias threads desde `Gpu::with`.
unsafe impl Send for Mapped {}
// SAFETY: idem.
unsafe impl Sync for Mapped {}

impl Mapped {
    /// As primeiras `rows` linhas. Em NV12, a cor vem depois de todas as linhas de luz da textura.
    ///
    /// # Safety
    ///
    /// A textura tem ao menos `rows` linhas, contando as de cor.
    pub unsafe fn rows(&self, rows: usize) -> &[u8] {
        // SAFETY: a placa emprestou todas as linhas, com `stride` bytes cada, e o empréstimo dura tanto
        // quanto `self`.
        unsafe { std::slice::from_raw_parts(self.data, self.stride * rows) }
    }
}

impl Drop for Mapped {
    fn drop(&mut self) {
        // SAFETY: desfaz o empréstimo feito em `Gpu::map`.
        unsafe { self.context.Unmap(&self.texture, 0) };
    }
}
