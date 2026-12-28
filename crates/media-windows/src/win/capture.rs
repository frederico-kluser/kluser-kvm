//! A captura do que a pessoa escolheu (`Windows.Graphics.Capture`).
//!
//! O sistema entrega cada imagem em uma thread dele. Só a mais nova fica guardada, e quem comprime a busca
//! quando tem a vez.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Graphics::Direct3D11::{D3D11_TEXTURE2D_DESC, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16G16B16A16_FLOAT;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, WM_QUIT,
};
use windows::core::{IInspectable, Interface, Ref, Result};

use super::gpu::{Gpu, Size};

/// Imagens que a captura tem em voo: a que está sendo comprimida, a mais nova e a que o sistema escreve.
const BUFFERS: i32 = 3;
/// O sistema entrega no máximo uma imagem neste intervalo. Bem menor que o de um quadro: em telas rápidas, a mais
/// nova é mais recente.
const INTERVAL: TimeSpan = TimeSpan::from_millis(6);

/// Uma imagem da tela, ainda na placa. Enquanto existe, a captura não escreve no lugar dela.
pub struct Shot {
    pub texture: ID3D11Texture2D,
    /// Parte da textura que tem imagem.
    pub size: Size,
    /// Tamanho do que é mostrado. É maior quando não cabe na textura.
    pub content: Size,
    /// Se a luz veio linear.
    pub is_hdr: bool,
    pub at: Instant,
    _frame: Direct3D11CaptureFrame,
}

/// O que aconteceu enquanto se esperava.
pub enum News {
    Shot(Shot),
    /// Nada mudou na tela.
    Nothing,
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

    /// Só a primeira chamada ganha o direito de fechar os objetos do sistema.
    fn close(&self) -> bool {
        // A sessão pode esperar a devolução da última textura. Ela precisa ser solta antes
        // de Close e fora do mutex que o aviso de chegada usa.
        let Some(last) = self.change(|state| {
            if std::mem::replace(&mut state.closed, true) {
                return None;
            }
            Some(state.newest.take())
        }) else {
            return false;
        };
        drop(last);
        true
    }
}

#[test]
fn a_fila_so_concede_um_fechamento() {
    let slot = Slot::default();
    assert!(slot.close());
    assert!(slot.lock().closed);
    assert!(!slot.close());
}

/// Uma captura aberta. Descartar fecha.
///
/// Ela não muda de tamanho nem de formato: para isso se abre outra e só depois se fecha esta. O sistema sabe
/// ajustar uma captura aberta (`Recreate`), mas aí a imagem seguinte só vem quando algo muda na tela, e uma imagem
/// de antes ainda pode chegar depois.
pub struct Capture(Handle);

impl Capture {
    /// Abre a captura do que foi escolhido, com lugar para imagens de até `size`, e com a luz linear se `is_hdr`.
    /// A borda do sistema aparece aqui.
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
        let arrival = pool.FrameArrived(&TypedEventHandler::<Pool, IInspectable>::new(
            move |pool: Ref<Pool>, _| {
                // Esvaziar até o fim: a que sobrasse seria entregue no lugar de uma mais nova.
                while let Some(frame) = pool.as_ref().and_then(|p| p.TryGetNextFrame().ok()) {
                    // A que sobra é solta fora da trava.
                    let (closed, _old) = to.change(|state| match state.closed {
                        true => (true, Some(frame)),
                        false => (false, state.newest.replace(frame)),
                    });
                    if closed {
                        break;
                    }
                }
                Ok(())
            },
        ))?;
        let session = pool.CreateCaptureSession(item)?;
        // Uma versão antiga do Windows não tem este ajuste, e usa o dela.
        let _ = session.SetMinUpdateInterval(INTERVAL);
        let capture = Self(Handle {
            session,
            arrival,
            pool,
            slot,
        });
        capture.0.session.StartCapture()?;
        Ok(capture)
    }

    /// Espera uma imagem mais nova que a última entregue.
    pub fn next(&self, until: Instant) -> Result<News> {
        let mut state = self.0.slot.lock();
        loop {
            if state.closed {
                return Ok(News::Closed);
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
                .0
                .slot
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Para fechar a captura de qualquer thread, mesmo com a dela ocupada.
    pub fn handle(&self) -> Handle {
        self.0.clone()
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// Encerra uma captura.
#[derive(Clone)]
pub struct Handle {
    session: GraphicsCaptureSession,
    arrival: i64,
    pool: Direct3D11CaptureFramePool,
    slot: Arc<Slot>,
}

impl Handle {
    /// Depois disto nada mais é capturado, e a borda do sistema some. Repetir não faz nada.
    pub fn close(&self) {
        if !self.slot.close() {
            return;
        }
        // Não deixar novos avisos entrarem durante o encerramento da sessão.
        // O que já estava em curso vê `closed` e também devolve seu quadro.
        let _ = self.pool.RemoveFrameArrived(self.arrival);
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

/// O que a pessoa escolheu. Quem abre o seletor mantém o apartamento e
/// atende as próprias mensagens mesmo com a imagem parada.
pub struct Source {
    pub item: GraphicsCaptureItem,
    notice: i64,
    gone: Arc<AtomicBool>,
}

impl Source {
    pub fn new(item: GraphicsCaptureItem) -> Result<Self> {
        type Item = GraphicsCaptureItem;
        let gone = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&gone);
        let closed = TypedEventHandler::<Item, IInspectable>::new(move |_, _| {
            flag.store(true, Ordering::Release);
            Ok(())
        });
        let notice = item.Closed(&closed)?;
        Ok(Self { item, notice, gone })
    }

    /// Uma janela minimizada ou escondida ainda existe. Consultar nome ou tamanho
    /// durante a destruição pode bloquear, por isso só usamos o aviso de fechamento.
    pub fn is_gone(&self) -> bool {
        if !self.gone.load(Ordering::Acquire) && !dispatch() {
            self.gone.store(true, Ordering::Release);
        }
        self.gone.load(Ordering::Acquire)
    }
}

/// Atende a fila da thread que criou o item. `false` se pediram para encerrar a thread.
pub(super) fn dispatch() -> bool {
    // Limitar o trabalho a cada vez. A fila vazia não deve parar a entrega dos quadros.
    let mut message = MSG::default();
    for _ in 0..32 {
        // SAFETY: a mensagem é escrita e despachada na mesma thread, sem travas da captura.
        unsafe {
            if !PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                break;
            }
            if message.message == WM_QUIT {
                return false;
            }
            DispatchMessageW(&message);
        }
    }
    true
}

impl Drop for Source {
    fn drop(&mut self) {
        let _ = self.item.RemoveClosed(self.notice);
    }
}

impl Shot {
    fn of(frame: Direct3D11CaptureFrame) -> Result<Self> {
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        // SAFETY: a superfície de uma captura é sempre uma textura.
        let texture: ID3D11Texture2D = unsafe { access.GetInterface() }?;
        let content = frame.ContentSize()?;
        let content = (content.Width.max(1) as u32, content.Height.max(1) as u32);
        let mut about = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: a chamada só escreve a descrição.
        unsafe { texture.GetDesc(&mut about) };
        Ok(Self {
            size: (content.0.min(about.Width), content.1.min(about.Height)),
            content,
            is_hdr: about.Format == DXGI_FORMAT_R16G16B16A16_FLOAT,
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
pub(super) fn now() -> i64 {
    let (mut count, mut second) = (0, 0);
    // SAFETY: as chamadas só escrevem os números, e nunca falham desde o Windows XP.
    unsafe {
        let _ = QueryPerformanceCounter(&mut count);
        let _ = QueryPerformanceFrequency(&mut second);
    }
    (i128::from(count) * 10_000_000 / i128::from(second.max(1))) as i64
}

/// Quando algo aconteceu, dado o relógio do sistema naquela hora.
pub(super) fn instant(at: i64) -> Instant {
    let age = Duration::from_nanos((now() - at).max(0) as u64 * 100);
    let now = Instant::now();
    now.checked_sub(age).unwrap_or(now)
}
