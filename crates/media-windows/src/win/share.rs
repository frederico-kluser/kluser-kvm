//! Quem mostra: do seletor ao último quadro, em uma thread só.

use std::sync::{Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use crate::pipe::Request;
use kkvm_media::{Area, Coded, End, STILL};
#[cfg(test)]
use kkvm_media::{Outlet, Turn};
use windows::Graphics::Capture::{GraphicsCaptureItem, GraphicsCaptureSession};
use windows::Win32::Foundation::{E_ACCESSDENIED, E_UNEXPECTED, HWND};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
use windows::core::Error;

use super::capture::{Capture, Handle, News, Shot, Source};
use super::converter::{Converter, Plan, extent};
use super::encoder::{Compressor, system_encoder};
use super::gpu::{Gpu, Size};
use super::library::Apartment;
use super::media::Media;
use super::monitors;
use super::pace::Pace;
use super::picker;
use crate::place::{self, Monitor};
use crate::size;

/// Tempo para uma captura nova entregar uma imagem. Mesmo uma tela parada dá uma.
const FIRST: Duration = Duration::from_secs(5);
/// Tempo para tudo fechar. Depois dele quem encerra não espera mais, mas a captura já parou.
const CLOSING: Duration = Duration::from_secs(3);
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
    pub fn captures(&self, handle: Handle) -> bool {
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
    // No Windows Server 2025 cada chamada a IsSupported deixa um handle
    // no processo. Guardar só a disponibilidade da API, nunca a autorização.
    // O seletor e a captura consultam o sistema de novo para cada pedido.
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    Media::open().is_some()
        && *SUPPORTED.get_or_init(|| GraphicsCaptureSession::IsSupported() == Ok(true))
        && system_encoder().is_ok()
}

/// O motivo que uma falha do sistema dá para o fim.
pub fn end_of(error: &Error) -> End {
    match error.code() {
        E_ACCESSDENIED => End::Denied,
        _ => End::Failed,
    }
}

/// O auxiliar recebe cada pedido pelo pipe. Nos testes de captura isolada
/// a própria bancada entrega a vez em memória.
pub(super) trait Feed {
    type Slot;
    fn chosen(&self, area: Option<Area>) -> Result<(), End>;
    fn turn(&self) -> Option<(Self::Slot, Request)>;
    fn give(&self, slot: Self::Slot, frame: Coded) -> Result<(), End>;
}

#[cfg(test)]
impl Feed for Outlet {
    type Slot = Turn;
    fn chosen(&self, area: Option<Area>) -> Result<(), End> {
        self.chosen(area);
        Ok(())
    }

    fn turn(&self) -> Option<(Turn, Request)> {
        let slot = self.turn()?;
        let request = Request {
            key: slot.key,
            quality: slot.quality,
        };
        Some((slot, request))
    }

    fn give(&self, slot: Turn, frame: Coded) -> Result<(), End> {
        slot.give(frame);
        Ok(())
    }
}

/// Mostra o que a pessoa escolher, até alguém encerrar.
pub(super) fn show(outlet: &impl Feed, line: &Line, parent: u32) -> Result<(), End> {
    if !is_possible() {
        return Err(End::Unsupported);
    }
    if monitors::list().is_empty() {
        return Err(End::NoMonitor);
    }
    // O item pertence à fila do seletor. Não a destruir entre a escolha e o último quadro.
    let _com = Apartment::enter().map_err(|e| end_of(&e))?;
    present(picker::pick(line, parent)?, Gpu::open, outlet, line)
}

/// Captura, comprime e entrega o que foi escolhido, com a placa que `card` abrir.
pub(super) fn present(
    item: GraphicsCaptureItem,
    card: impl FnOnce() -> windows::core::Result<Gpu>,
    outlet: &impl Feed,
    line: &Line,
) -> Result<(), End> {
    let source = Source::new(item).map_err(|e| end_of(&e))?;
    let mut place = Place::of(&source.item)?;
    outlet.chosen(place.area)?;
    // Sem quem veja, nada é capturado: a primeira vez só vem quando o outro lado está pronto.
    let mut next = outlet.turn();
    if next.is_none() {
        return Ok(());
    }
    let _pace = Pace::keep();
    let gpu = card().map_err(|e| end_of(&e))?;
    let mut stage = Stage::open(gpu, &source, line, &place)?;
    while let Some((slot, turn)) = next.take().or_else(|| outlet.turn()) {
        let content = stage.look(turn.key)?;
        // Uma imagem do lugar antigo nunca sai depois de o novo ser dito. A vez é largada: o quadro dela seria
        // descartado.
        if place.moves(&source.item, content)? {
            drop(slot);
            outlet.chosen(place.area)?;
            stage.forget();
            stage.renew(place.size)?;
            continue;
        }
        let coded = stage.press(&turn).map_err(|e| end_of(&e))?;
        outlet.give(slot, coded)?;
        let (width, height) = stage.room;
        if content.0 > width || content.1 > height {
            // Uma janela cresceu, e a imagem veio cortada. Com lugar para uma tela inteira, isso não se repete a cada
            // movimento de quem a estica.
            let (most_width, most_height) = monitors::largest(&place.monitors);
            stage.renew((content.0.max(most_width), content.1.max(most_height)))?;
        } else if stage.light.changes(&place) {
            stage.renew(stage.room)?;
        }
    }
    Ok(())
}

/// A captura e o que transforma as imagens dela em quadros.
struct Stage<'a> {
    source: &'a Source,
    line: &'a Line,
    light: Light,
    /// Maior imagem que cabe nela.
    room: Size,
    /// A última imagem, que se repete quando nada muda, e o branco dela, se veio com a luz linear.
    shot: Option<(Shot, Option<f32>)>,
    /// Se ela já passou pelo conversor.
    is_drawn: bool,
    converter: Option<Converter>,
    // Na saída normal ou com erro, devolva o último quadro antes de fechar a sessão e a placa.
    capture: Capture,
    compressor: Compressor,
    gpu: Gpu,
}

impl<'a> Stage<'a> {
    fn open(gpu: Gpu, source: &'a Source, line: &'a Line, place: &Place) -> Result<Self, End> {
        let light = Light::of(place).map_err(|e| end_of(&e))?;
        Ok(Self {
            capture: capture(&gpu, source, line, place.size, light.white.is_some())?,
            room: place.size,
            source,
            line,
            gpu,
            light,
            shot: None,
            is_drawn: false,
            converter: None,
            compressor: Compressor::default(),
        })
    }

    /// Espera uma imagem nova. Se nada muda por um tempo, ou se é preciso um quadro que se decodifique sozinho,
    /// vale a última outra vez. Devolve o tamanho do que é mostrado.
    fn look(&mut self, key: bool) -> Result<Size, End> {
        let since = Instant::now();
        let wait = match self.shot {
            Some(_) if key => Duration::ZERO,
            _ => STILL,
        };
        loop {
            let news = self.capture.next(Instant::now() + wait);
            if self.source.is_gone() {
                return Err(End::SourceGone);
            }
            match (news.map_err(|e| end_of(&e))?, &self.shot) {
                (News::Shot(shot), _) => {
                    let content = shot.content;
                    let white = self.light.white.filter(|_| shot.is_hdr);
                    self.shot = Some((shot, white));
                    self.is_drawn = false;
                    return Ok(content);
                }
                (News::Closed, _) => return Err(End::Cancelled),
                (News::Nothing, Some((shot, _))) => return Ok(shot.content),
                // Nenhuma imagem em tanto tempo é uma captura que não funciona.
                (News::Nothing, None) if since.elapsed() > FIRST => return Err(End::Failed),
                (News::Nothing, None) => {}
            }
        }
    }

    /// Larga a imagem que tem: ela não serve mais, nem repetida.
    fn forget(&mut self) {
        self.shot = None;
    }

    /// Troca a captura por outra do mesmo item, com lugar para imagens de até `room`. A última imagem ainda serve até
    /// a nova trazer uma.
    fn renew(&mut self, room: Size) -> Result<(), End> {
        let is_hdr = self.light.white.is_some();
        self.capture = capture(&self.gpu, self.source, self.line, room, is_hdr)?;
        self.room = room;
        Ok(())
    }

    fn press(&mut self, turn: &Request) -> windows::core::Result<Coded> {
        let (shot, white) = self.shot.as_ref().ok_or(E_UNEXPECTED)?;
        let plan = Plan {
            from: shot.size,
            texture: extent(&shot.texture),
            to: size::frame(shot.size, turn.quality.pixels),
            white: *white,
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
        let image = converter.image();
        let (key, bytes) = self
            .compressor
            .press(&self.gpu, image, turn.quality, turn.key)?;
        self.gpu.check()?;
        Ok(Coded {
            key,
            at,
            bytes: bytes.into(),
        })
    }
}

/// Abre uma captura que `line` alcança. A anterior ainda está aberta: a borda do sistema não pisca.
pub fn capture(
    gpu: &Gpu,
    source: &Source,
    line: &Line,
    room: Size,
    is_hdr: bool,
) -> Result<Capture, End> {
    let new = Capture::open(gpu, &source.item, room, is_hdr);
    let new = new.map_err(|e| match source.is_gone() {
        true => End::SourceGone,
        false => end_of(&e),
    })?;
    match line.captures(new.handle()) {
        true => Ok(new),
        false => Err(End::Cancelled),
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

    /// Vê de novo, se algo mudou, e diz se a captura precisa de outro formato. Em HDR a pessoa pode mudar o branco a
    /// qualquer hora, e nada avisa.
    fn changes(&mut self, place: &Place) -> bool {
        // SAFETY: só pergunta.
        let is_current = unsafe { self.factory.IsCurrent() }.as_bool();
        if is_current && (self.white.is_none() || self.checked.elapsed() < LIGHT) {
            return false;
        }
        let was_hdr = self.white.is_some();
        if let Ok(new) = Self::of(place) {
            *self = new;
        }
        self.white.is_some() != was_hdr
    }
}

/// Onde está o que foi escolhido, e como os monitores estavam quando se viu isso.
struct Place {
    monitors: Vec<Monitor>,
    size: Size,
    /// O monitor escolhido, se é certo qual é. Uma janela nunca passa a ter lugar depois.
    chosen: Option<Monitor>,
    area: Option<Area>,
}

impl Place {
    fn of(item: &GraphicsCaptureItem) -> Result<Self, End> {
        let name = item.DisplayName().map_err(|e| end_of(&e))?;
        let name = name.to_string_lossy();
        let size = monitors::size(item).ok_or(End::SourceGone)?;
        let monitors = monitors::list();
        let chosen = place::find(&name, size, &monitors::offers(&monitors));
        Ok(Self {
            monitors,
            size,
            chosen,
            area: chosen.map(|monitor| monitor.area),
        })
    }

    /// Vê de novo onde está, agora que uma imagem tem o tamanho `content`. Diz se mudou de lugar.
    fn moves(&mut self, item: &GraphicsCaptureItem, content: Size) -> Result<bool, End> {
        let monitors = monitors::list();
        let have_changed = monitors != self.monitors;
        if !have_changed && content == self.size {
            return Ok(false);
        }
        // Se os monitores mudaram, a imagem pode ser de antes, e quem sabe o tamanho é o sistema.
        self.size = match have_changed {
            true => monitors::size(item).ok_or(End::SourceGone)?,
            false => content,
        };
        self.monitors = monitors;
        let Some(chosen) = &self.chosen else {
            return Ok(false);
        };
        let area = place::follow(chosen, self.size, &self.monitors).ok_or(End::SourceGone)?;
        Ok(std::mem::replace(&mut self.area, area) != area)
    }
}
