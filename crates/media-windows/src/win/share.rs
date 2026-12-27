//! Quem mostra: do seletor ao último quadro, em uma thread só.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use kkvm_media::{Area, Coded, End, Outlet, STILL, Turn, fit};
use windows::Graphics::Capture::{GraphicsCaptureItem, GraphicsCaptureSession};
use windows::Win32::Foundation::{E_ACCESSDENIED, E_UNEXPECTED, HWND};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
use windows::core::Error;

use super::capture::{Capture, Handle, News, Shot};
use super::converter::{Converter, Plan, size_of};
use super::encoder::{Encoder, system_encoder};
use super::gpu::{Gpu, Size};
use super::media::Media;
use super::monitors::{self, Monitor};
use super::picker;
use crate::place;

/// Tempo para a captura entregar uma imagem, ao abrir ou ao mudar de tamanho. Mesmo uma tela parada dá uma.
const FIRST: Duration = Duration::from_secs(5);
/// Tempo para tudo fechar. Depois dele quem encerra não espera mais, mas a captura já parou.
const CLOSING: Duration = Duration::from_secs(3);
/// Nenhum codificador aceita um lado menor. Só uma janela minúscula chega aqui, e fica esticada.
const SMALLEST: u32 = 32;
/// De quanto em quanto tempo ver se a tela entrou em HDR ou mudou de branco. Nada avisa.
const LIGHT: Duration = Duration::from_secs(1);

/// O que quem encerra alcança, de qualquer thread.
#[derive(Default)]
pub struct Line {
    state: Mutex<State>,
    finished: Condvar,
}

#[derive(Default)]
struct State {
    is_stopped: bool,
    is_finished: bool,
    /// Janela-dona do seletor, enquanto ele está aberto. Um número, porque o tipo não muda de thread.
    picker: Option<isize>,
    capture: Option<Handle>,
}

impl Line {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Se já mandaram parar.
    pub fn is_stopped(&self) -> bool {
        self.lock().is_stopped
    }

    /// Diz quem acordar para fechar o seletor.
    pub fn opens_picker(&self, owner: Option<HWND>) {
        self.lock().picker = owner.map(|window| window.0 as isize);
    }

    /// A captura começou. `false` se já mandaram parar.
    fn captures(&self, handle: Handle) -> bool {
        let mut state = self.lock();
        state.capture = Some(handle);
        !state.is_stopped
    }

    /// Fecha o seletor ou a captura, e espera a thread acabar.
    pub fn stop(&self) {
        let mut state = self.lock();
        state.is_stopped = true;
        let (picker, capture) = (state.picker, state.capture.take());
        drop(state);
        // Daqui mesmo: a thread da captura pode estar presa no codificador, e a borda some já.
        if let Some(capture) = capture {
            capture.close();
        }
        if let Some(owner) = picker {
            picker::wake(HWND(owner as *mut _));
        }
        let state = self.lock();
        let _ = self
            .finished
            .wait_timeout_while(state, CLOSING, |state| !state.is_finished);
    }

    /// A thread acabou, e não sobrou nada dela.
    pub fn finish(&self) {
        let mut state = self.lock();
        state.is_finished = true;
        state.capture = None;
        drop(state);
        self.finished.notify_all();
    }
}

/// Se este computador pode mostrar a tela. Não abre nada.
pub fn is_possible() -> bool {
    Media::open().is_some()
        && GraphicsCaptureSession::IsSupported() == Ok(true)
        && system_encoder().is_ok()
}

/// O motivo que uma falha do sistema dá para o fim.
pub fn end_of(error: &Error) -> End {
    match error.code() {
        E_ACCESSDENIED => End::Denied,
        _ => End::Failed,
    }
}

/// Mostra o que a pessoa escolher, até alguém encerrar.
pub fn run(outlet: &Outlet, line: &Line) {
    if let Err(why) = show(outlet, line) {
        outlet.end(why);
    }
}

fn show(outlet: &Outlet, line: &Line) -> Result<(), End> {
    if !is_possible() {
        return Err(End::Unsupported);
    }
    if monitors::list().is_empty() {
        return Err(End::NoMonitor);
    }
    let item = picker::pick(line)?;
    present(&item, outlet, line)
}

/// Captura, comprime e entrega o que foi escolhido.
pub fn present(item: &GraphicsCaptureItem, outlet: &Outlet, line: &Line) -> Result<(), End> {
    let mut place = Place::of(item).map_err(|e| end_of(&e))?;
    outlet.chosen(place.area);
    // Sem quem veja, nada é capturado: a primeira vez só vem quando o outro lado está pronto.
    let mut next = outlet.turn();
    if next.is_none() {
        return Ok(());
    }
    let mut stage = Stage::open(item, &place).map_err(|e| end_of(&e))?;
    if !line.captures(stage.capture.handle()) {
        return Ok(());
    }
    let mut has_skipped = false;
    while let Some(turn) = next.take().or_else(|| outlet.turn()) {
        let content = match stage.look(turn.key)? {
            Some(content) => content,
            None => return Ok(()),
        };
        // Uma imagem do lugar antigo nunca sai depois de o novo ser dito. A vez é largada: o quadro dela seria
        // descartado.
        if place.moves(content) {
            drop(turn);
            outlet.chosen(place.area);
            stage.renew(&place).map_err(|e| end_of(&e))?;
            continue;
        }
        // Uma janela mudou de tamanho, e a imagem veio cortada. Espera uma inteira, mas não duas vezes seguidas:
        // enquanto a pessoa a estica, toda imagem vem assim.
        let is_whole = content == stage.capture.size();
        if !is_whole && !std::mem::replace(&mut has_skipped, true) {
            stage.renew(&place).map_err(|e| end_of(&e))?;
            continue;
        }
        has_skipped = false;
        let coded = stage.press(&turn).map_err(|e| end_of(&e))?;
        turn.give(coded);
        if !is_whole || stage.light.changes(&place) {
            stage.renew(&place).map_err(|e| end_of(&e))?;
        }
    }
    Ok(())
}

/// A captura e o que transforma as imagens dela em quadros.
struct Stage {
    gpu: Gpu,
    capture: Capture,
    light: Light,
    /// A última imagem, que se repete quando nada muda.
    shot: Option<Shot>,
    /// Se ela já passou pelo conversor.
    is_drawn: bool,
    converter: Option<Converter>,
    encoder: Option<Encoder>,
}

impl Stage {
    fn open(item: &GraphicsCaptureItem, place: &Place) -> windows::core::Result<Self> {
        let gpu = Gpu::open()?;
        let light = Light::of(place)?;
        let capture = Capture::open(&gpu, item, place.size, light.white.is_some())?;
        Ok(Self {
            gpu,
            capture,
            light,
            shot: None,
            is_drawn: false,
            converter: None,
            encoder: None,
        })
    }

    /// Espera uma imagem nova. Se nada muda por um tempo, ou se é preciso um quadro que se decodifique sozinho,
    /// vale a última outra vez. Devolve o tamanho do que é mostrado, ou `None` se alguém encerrou.
    fn look(&mut self, key: bool) -> Result<Option<Size>, End> {
        let wait = match self.shot {
            Some(_) if key => Duration::ZERO,
            Some(_) => STILL,
            None => FIRST,
        };
        let news = self.capture.next(Instant::now() + wait);
        match news.map_err(|e| end_of(&e))? {
            News::Shot(shot) => {
                self.shot = Some(shot);
                self.is_drawn = false;
            }
            News::Nothing => {}
            News::Gone => return Err(End::SourceGone),
            News::Closed => return Ok(None),
        }
        // Nenhuma imagem em tanto tempo é uma captura que não funciona.
        let shot = self.shot.as_ref().ok_or(End::Failed)?;
        Ok(Some(shot.content))
    }

    /// Larga as imagens que tem e pede outras, do tamanho novo.
    fn renew(&mut self, place: &Place) -> windows::core::Result<()> {
        self.shot = None;
        self.capture.renew(place.size, self.light.white.is_some())
    }

    fn press(&mut self, turn: &Turn) -> windows::core::Result<Coded> {
        let shot = self.shot.as_ref().ok_or(E_UNEXPECTED)?;
        let (width, height) = shot.size;
        let (width, height) = fit(width, height, turn.quality.pixels);
        let plan = Plan {
            from: shot.size,
            texture: size_of(&shot.texture),
            to: (width.max(SMALLEST), height.max(SMALLEST)),
            white: self.light.white,
        };
        let converter = match &mut self.converter {
            Some(converter) if converter.plan == plan => converter,
            old => {
                self.is_drawn = false;
                old.insert(Converter::new(&self.gpu, plan)?)
            }
        };
        let at = match std::mem::replace(&mut self.is_drawn, true) {
            true => Instant::now(),
            false => {
                converter.draw(&self.gpu, &shot.texture)?;
                shot.at
            }
        };
        let (encoder, is_new) = match &mut self.encoder {
            Some(encoder) if encoder.size == plan.to => (encoder, false),
            old => {
                // O anterior sai antes: algumas placas só têm lugar para poucos.
                *old = None;
                let new = Encoder::open(&self.gpu, plan.to, turn.quality)?;
                (old.insert(new), true)
            }
        };
        encoder.tune(turn.quality.bitrate);
        let (key, bytes) = encoder.press(&self.gpu, converter.image(), turn.key || is_new)?;
        Ok(Coded {
            key,
            at,
            bytes: bytes.into(),
        })
    }
}

/// Se a tela está em HDR, e o valor do branco comum nela.
struct Light {
    white: Option<f32>,
    /// Deixa de valer quando a placa, os monitores ou o modo de cor mudam.
    factory: IDXGIFactory1,
    checked: Instant,
}

impl Light {
    fn of(place: &Place) -> windows::core::Result<Self> {
        Ok(Self {
            // SAFETY: só cria o objeto.
            factory: unsafe { CreateDXGIFactory1() }?,
            white: monitors::white(&place.monitors, place.area),
            checked: Instant::now(),
        })
    }

    /// Vê de novo, se algo mudou. Em HDR a pessoa pode mudar o branco a qualquer hora, e nada avisa.
    fn changes(&mut self, place: &Place) -> bool {
        // SAFETY: só pergunta.
        let is_current = unsafe { self.factory.IsCurrent() }.as_bool();
        if is_current && (self.white.is_none() || self.checked.elapsed() < LIGHT) {
            return false;
        }
        let before = self.white;
        if let Ok(new) = Self::of(place) {
            *self = new;
        }
        self.white != before
    }
}

/// Onde está o que foi escolhido, e como os monitores estavam quando se viu isso.
struct Place {
    name: String,
    size: Size,
    monitors: Vec<Monitor>,
    area: Option<Area>,
}

impl Place {
    fn of(item: &GraphicsCaptureItem) -> windows::core::Result<Self> {
        let mut place = Self {
            name: item.DisplayName()?.to_string_lossy(),
            size: monitors::size(item)?,
            monitors: monitors::list(),
            area: None,
        };
        place.find();
        Ok(place)
    }

    fn find(&mut self) {
        self.area = place::find(&self.name, self.size, &monitors::offers(&self.monitors));
    }

    /// Vê de novo onde está, agora que uma imagem tem o tamanho `size`. Diz se mudou de lugar.
    fn moves(&mut self, size: Size) -> bool {
        let monitors = monitors::list();
        if (&monitors, size) == (&self.monitors, self.size) {
            return false;
        }
        (self.monitors, self.size) = (monitors, size);
        let before = self.area;
        self.find();
        self.area != before
    }
}
