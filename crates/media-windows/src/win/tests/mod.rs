//! Ensaios no Windows de verdade.
//!
//! Os de [`codec`], [`colors`] e [`fake`] só usam memória e a placa, e rodam em qualquer Windows. Os outros
//! mostram janelas, capturam a tela e mexem no mouse: só rodam na máquina que o GitHub cria para um job, ou com
//! `KKVM_ENSAIO_REAL=1`.

mod canvas;
mod capture;
mod codec;
mod colors;
mod fake;
mod measure;
mod picker;
mod share;

use std::fmt::Arguments;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{sleep, spawn};
use std::time::{Duration, Instant};

use kkvm_lab::scene;
use kkvm_media::{Colors, Layout, Matrix, Picture};
use windows::Win32::Graphics::Direct3D11::{D3D11_BIND_SHADER_RESOURCE, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12};

use super::converter::{Converter, Plan, extent};
use super::gpu::{Gpu, Size};

/// Escreve no registro do CI mesmo quando o ensaio passa. Só contagens e tempos.
fn report(line: Arguments<'_>) {
    let _ = writeln!(std::io::stdout().lock(), "medida: {line}");
}

/// Espera uma condição, com prazo folgado: o ensaio não depende de quando a máquina atende.
#[track_caller]
fn eventually(what: &str, mut condition: impl FnMut() -> bool) -> Duration {
    let started = Instant::now();
    while !condition() {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "não aconteceu: {what}"
        );
        sleep(Duration::from_millis(1));
    }
    started.elapsed()
}

/// A vez de um ensaio usar a tela, com prazo. Vencido, o processo inteiro termina, e as janelas vão junto.
struct Turn {
    over: Arc<AtomicBool>,
    _turn: MutexGuard<'static, ()>,
}

/// Um ensaio por vez: todos usam a mesma tela e o mesmo mouse.
static TURN: Mutex<()> = Mutex::new(());

/// `None` em uma máquina que pode estar em uso por alguém.
fn screen() -> Option<Turn> {
    let is_disposable =
        std::env::var_os("RUNNER_ENVIRONMENT").is_some_and(|kind| kind == "github-hosted");
    if !is_disposable && !std::env::var_os("KKVM_ENSAIO_REAL").is_some_and(|value| value == "1") {
        println!("pulado: usa a tela e o mouse. Peça com KKVM_ENSAIO_REAL=1 em uma máquina livre.");
        return None;
    }
    let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let over = Arc::new(AtomicBool::new(false));
    spawn({
        let over = Arc::clone(&over);
        move || {
            let limit = Instant::now() + Duration::from_secs(90);
            while !over.load(Ordering::Acquire) {
                if Instant::now() > limit {
                    report(format_args!("ensaio interrompido pelo prazo"));
                    std::process::exit(3);
                }
                sleep(Duration::from_millis(100));
            }
        }
    });
    super::know_dpi();
    assert!(super::library::start_com());
    Some(Turn { over, _turn: turn })
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.over.store(true, Ordering::Release);
    }
}

/// A cena, como a tela a entregaria.
fn screenshot(gpu: &Gpu, size: Size, number: u32) -> ID3D11Texture2D {
    let bytes = scene::bgra(size, number);
    let format = DXGI_FORMAT_B8G8R8A8_UNORM;
    let data = Some((&bytes[..], size.0 * 4));
    gpu.texture(size, format, D3D11_BIND_SHADER_RESOURCE, data)
        .expect("textura")
}

/// Um plano que não muda nada além do formato.
fn plain(size: Size) -> Plan {
    Plan {
        from: size,
        texture: size,
        to: size,
        white: None,
    }
}

/// A cena, como o codificador a recebe.
fn frame(gpu: &Gpu, size: Size, number: u32) -> ID3D11Texture2D {
    let mut converter = Converter::new(gpu, plain(size)).expect("conversor");
    converter
        .draw(gpu, &screenshot(gpu, size, number))
        .expect("desenho");
    converter.image().clone()
}

/// Uma textura NV12, lida de volta como quem assiste a veria.
fn seen(gpu: &Gpu, image: &ID3D11Texture2D) -> Picture {
    let (width, height) = extent(image);
    let staging = gpu
        .readable((width, height), DXGI_FORMAT_NV12)
        .expect("textura de leitura");
    // SAFETY: as duas têm o mesmo tamanho e formato.
    unsafe { gpu.context.CopyResource(&staging, image) };
    let mapped = gpu.map(&staging).expect("leitura");
    let area = mapped.stride * height as usize;
    // SAFETY: NV12 tem as linhas de luz e mais metade delas de cor.
    let bytes = unsafe { mapped.rows(height as usize * 3 / 2) };
    let planes = vec![
        (bytes[..area].to_vec(), mapped.stride),
        (bytes[area..].to_vec(), mapped.stride),
    ];
    Picture {
        width,
        height,
        layout: Layout::Nv12,
        colors: VIDEO,
        planes: Arc::new(planes),
    }
}

/// As cores combinadas.
const VIDEO: Colors = Colors {
    matrix: Matrix::Bt709,
    full: false,
};

/// O número da cena em uma imagem, ou o que está errado nela.
fn number(picture: &Picture) -> Result<u32, String> {
    let size = (picture.width, picture.height);
    scene::read(size, |x, y| picture.rgb(x, y))
}
