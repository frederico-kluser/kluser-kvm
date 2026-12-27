//! A captura do que a pessoa escolheu (`Windows.Graphics.Capture`).
//!
//! O sistema avisa de cada imagem em uma thread dele. Só a mais nova fica guardada, e quem comprime a busca
//! quando tem a vez.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::core::{IInspectable, Interface, Ref, Result};

use super::converter::size_of;
use super::gpu::{Gpu, Size};

/// Imagens que a captura tem em voo: a que está sendo comprimida, a mais nova e a que o sistema escreve.
const BUFFERS: i32 = 3;
/// O sistema entrega no máximo uma imagem neste intervalo. Menor que o de um quadro, para a mais nova ser
/// recente também em telas de 120 ou 144 Hz.
const INTERVAL: TimeSpan = TimeSpan::from_millis(8);

/// Uma imagem da tela, ainda na placa. Enquanto existe, a captura não escreve no lugar dela.
pub struct Shot {
    pub texture: ID3D11Texture2D,
    /// Parte da textura que tem imagem.
    pub size: Size,
    /// Tamanho do que é mostrado. É outro quando acabou de mudar.
    pub content: Size,
    pub at: Instant,
    _frame: Direct3D11CaptureFrame,
}

/// O que aconteceu enquanto se esperava.
pub enum News {
    Shot(Shot),
    /// Nada mudou na tela.
    Nothing,
    /// O que era mostrado deixou de existir.
    Gone,
    /// Alguém encerrou a captura.
    Closed,
}

#[derive(Default)]
struct Slot {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    newest: Option<Direct3D11CaptureFrame>,
    /// Imagens de antes disto não servem mais.
    since: i64,
    gone: bool,
    closed: bool,
}

impl Slot {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change<R>(&self, change: impl FnOnce(&mut State) -> R) -> R {
        let result = change(&mut self.lock());
        self.changed.notify_all();
        result
    }
}

/// Uma captura aberta. Descartar fecha.
pub struct Capture {
    device: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    slot: Arc<Slot>,
    size: Size,
}

impl Capture {
    /// Abre a captura do que foi escolhido, com a luz linear se `is_hdr`. A borda do sistema aparece aqui.
    pub fn open(gpu: &Gpu, item: &GraphicsCaptureItem, size: Size, is_hdr: bool) -> Result<Self> {
        let dxgi: IDXGIDevice = gpu.device.cast()?;
        // SAFETY: a placa está viva, e o que volta guarda uma referência a ela.
        let device: IDirect3DDevice =
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }?.cast()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &device,
            format(is_hdr),
            BUFFERS,
            whole(size),
        )?;
        let slot = Arc::new(Slot::default());
        let to = Arc::clone(&slot);
        type Pool = Direct3D11CaptureFramePool;
        pool.FrameArrived(&TypedEventHandler::<Pool, IInspectable>::new(
            move |pool: Ref<Pool>, _| {
                // Esvaziar até o fim: a que sobrasse seria entregue no lugar de uma mais nova.
                while let Some(frame) = pool.as_ref().and_then(|p| p.TryGetNextFrame().ok()) {
                    let at = frame.SystemRelativeTime()?.duration;
                    // A que sobra é solta fora da trava.
                    let _old = to.change(|state| match state.closed || at < state.since {
                        true => Some(frame),
                        false => state.newest.replace(frame),
                    });
                }
                Ok(())
            },
        ))?;
        let to = Arc::clone(&slot);
        item.Closed(
            &TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
                to.change(|state| state.gone = true);
                Ok(())
            }),
        )?;
        let session = pool.CreateCaptureSession(item)?;
        // Uma versão antiga do Windows não tem este ajuste, e usa o dela.
        let _ = session.SetMinUpdateInterval(INTERVAL);
        let capture = Self {
            device,
            pool,
            session,
            slot,
            size,
        };
        capture.session.StartCapture()?;
        Ok(capture)
    }

    /// Espera uma imagem mais nova que a última entregue.
    pub fn next(&self, until: Instant) -> Result<News> {
        let mut state = self.slot.lock();
        loop {
            if state.closed {
                return Ok(News::Closed);
            }
            if state.gone {
                return Ok(News::Gone);
            }
            if let Some(frame) = state.newest.take() {
                drop(state);
                return Shot::of(frame).map(News::Shot);
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(News::Nothing);
            }
            state = self
                .slot
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Joga fora o que já foi capturado e recomeça com outro tamanho ou outra luz.
    pub fn renew(&mut self, size: Size, is_hdr: bool) -> Result<()> {
        let _old = {
            let mut state = self.slot.lock();
            // Uma imagem de antes pode estar a caminho em outra thread.
            state.since = now();
            state.newest.take()
        };
        self.size = size;
        self.pool
            .Recreate(&self.device, format(is_hdr), BUFFERS, whole(size))
    }

    /// Tamanho das imagens pedidas ao sistema.
    pub fn size(&self) -> Size {
        self.size
    }

    /// Para fechar a captura de qualquer thread, mesmo com a dela ocupada.
    pub fn handle(&self) -> Handle {
        Handle {
            session: self.session.clone(),
            pool: self.pool.clone(),
            slot: Arc::clone(&self.slot),
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.handle().close();
    }
}

/// Encerra uma captura.
pub struct Handle {
    session: GraphicsCaptureSession,
    pool: Direct3D11CaptureFramePool,
    slot: Arc<Slot>,
}

impl Handle {
    /// Depois disto nada mais é capturado, e a borda do sistema some. Repetir não faz nada.
    pub fn close(&self) {
        let _old = self.slot.change(|state| {
            state.closed = true;
            state.newest.take()
        });
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

impl Shot {
    fn of(frame: Direct3D11CaptureFrame) -> Result<Self> {
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        // SAFETY: a superfície de uma captura é sempre uma textura.
        let texture: ID3D11Texture2D = unsafe { access.GetInterface() }?;
        let content = frame.ContentSize()?;
        let content = (content.Width.max(1) as u32, content.Height.max(1) as u32);
        let (width, height) = size_of(&texture);
        Ok(Self {
            // Enquanto a textura não acompanha o tamanho novo, só parte da imagem cabe nela.
            size: (content.0.min(width), content.1.min(height)),
            content,
            at: instant(frame.SystemRelativeTime()?.duration),
            texture,
            _frame: frame,
        })
    }
}

fn format(is_hdr: bool) -> DirectXPixelFormat {
    match is_hdr {
        true => DirectXPixelFormat::R16G16B16A16Float,
        false => DirectXPixelFormat::B8G8R8A8UIntNormalized,
    }
}

fn whole((width, height): Size) -> SizeInt32 {
    SizeInt32 {
        Width: width as i32,
        Height: height as i32,
    }
}

/// O relógio do sistema, em unidades de 100 ns, como o das imagens.
fn now() -> i64 {
    let (mut count, mut second) = (0, 0);
    // SAFETY: as chamadas só escrevem os números, e nunca falham desde o Windows XP.
    unsafe {
        let _ = QueryPerformanceCounter(&mut count);
        let _ = QueryPerformanceFrequency(&mut second);
    }
    (i128::from(count) * 10_000_000 / i128::from(second.max(1))) as i64
}

/// Quando algo aconteceu, dado o relógio do sistema naquela hora.
fn instant(at: i64) -> Instant {
    let age = Duration::from_nanos((now() - at).max(0) as u64 * 100);
    let now = Instant::now();
    now.checked_sub(age).unwrap_or(now)
}
