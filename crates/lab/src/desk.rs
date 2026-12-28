use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use kkvm_platform::{
    Availability, Backend, Cancel, Capability, Capture, CaptureOptions, DeviceError, Diagnosis,
    Function, Held, InjectError, Injector, KeyUsage, LocalSink, LocalWatch, Monitor, Phase,
    Platform, Purpose, RepeatOwner, ScrollUnit, SessionKind, Tap, TapState, Verdict, denormalize,
};

use crate::Action;

/// 1/256 de pixel, a unidade de movimento do protocolo.
const SUBPIXEL: i32 = 256;

/// O que os aplicativos do computador simulado receberam, fora o movimento.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    /// Tecla ou botão.
    Held(Held, Phase),
    /// Rolagem.
    Scroll(i32, i32, ScrollUnit),
}

/// Computador simulado: uma pessoa com teclado e mouse, aplicativos que recebem o que sobra e as mesmas
/// portas que um sistema de verdade abre ao programa.
///
/// Nada toca o computador onde o ensaio roda.
#[derive(Clone, Default)]
pub struct Desk {
    state: Arc<Mutex<State>>,
    /// Se o processo que usa esta cópia morreu.
    dead: Arc<AtomicBool>,
}

#[derive(Default)]
struct State {
    /// O que a pessoa segura.
    physical: Vec<Held>,
    /// O que os aplicativos veem pressionado, não importa por quem.
    pressed: Vec<Held>,
    seen: Vec<Seen>,
    /// Ponteiro, em 1/256 de pixel.
    cursor: (i64, i64),
    tap: Option<Arc<dyn Tap>>,
    released: Option<Instant>,
    watch: Option<Arc<dyn LocalSink>>,
    monitors: Vec<Monitor>,
    refused: HashMap<Function, DeviceError>,
    injection: Option<InjectError>,
    stall: Duration,
    window_only: bool,
    session: Option<SessionKind>,
}

impl State {
    fn deliver(&mut self, held: Held, phase: Phase) {
        self.pressed.retain(|h| *h != held);
        if phase == Phase::Down {
            self.pressed.push(held);
        }
        self.seen.push(Seen::Held(held, phase));
    }

    fn shift(&mut self, dx: i64, dy: i64) {
        self.cursor.0 += dx;
        self.cursor.1 += dy;
    }
}

/// O que a pessoa faz.
impl Desk {
    /// Computador em repouso, com um monitor e todas as permissões.
    pub fn new() -> Self {
        let desk = Self::default();
        desk.set_monitors(vec![Monitor {
            index: 0,
            x: 0,
            y: 0,
            width: 1_920,
            height: 1_080,
            scale_milli: 1_000,
            primary: true,
        }]);
        desk
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Estado para aplicar um evento, se o sistema estiver aceitando.
    fn applying(&self) -> Result<MutexGuard<'_, State>, InjectError> {
        let stall = std::mem::take(&mut self.state().stall);
        std::thread::sleep(stall);
        let state = self.state();
        match state.injection {
            // Quem morreu não faz mais nada, e nem recebe esta resposta.
            _ if self.dead.load(Ordering::Relaxed) => Err(InjectError::Rejected),
            Some(error) => Err(error),
            None => Ok(state),
        }
    }

    /// Pressiona ou solta uma tecla ou um botão.
    pub fn hold(&self, held: Held, phase: Phase) {
        let mut state = self.state();
        state.physical.retain(|h| *h != held);
        if phase == Phase::Down {
            state.physical.push(held);
        }
        let tapped = state.tap.as_ref().map(|tap| match held {
            Held::Key(key) => tap.key(key, phase, Some(false)),
            Held::Button(button) => tap.button(button, phase),
        });
        let watched = match (&state.watch, held) {
            (Some(watch), Held::Key(key)) => Some(watch.key(key, phase)),
            _ => None,
        };
        if ![tapped, watched].contains(&Some(Verdict::Swallow)) {
            state.deliver(held, phase);
        }
    }

    /// Aperta e solta uma tecla.
    pub fn tap(&self, key: KeyUsage) {
        self.hold(Held::Key(key), Phase::Down);
        self.hold(Held::Key(key), Phase::Up);
    }

    /// Move o mouse, em 1/256 de pixel.
    pub fn motion(&self, dx: i32, dy: i32) {
        let mut state = self.state();
        let verdict = state.tap.as_ref().map(|tap| tap.motion(dx, dy));
        if verdict != Some(Verdict::Swallow) {
            state.shift(dx.into(), dy.into());
        }
    }

    /// Gira a roda.
    pub fn scroll(&self, dx: i32, dy: i32, unit: ScrollUnit) {
        let mut state = self.state();
        let verdict = state.tap.as_ref().map(|tap| tap.scroll(dx, dy, unit));
        if verdict != Some(Verdict::Swallow) {
            state.seen.push(Seen::Scroll(dx, dy, unit));
        }
    }

    /// Executa uma ação de [`crate::Load`].
    pub fn act(&self, action: Action) {
        match action {
            Action::Key(key, phase) => self.hold(Held::Key(key), phase),
            Action::Button(button, phase) => self.hold(Held::Button(button), phase),
            Action::Move(dx, dy) => self.motion(dx * SUBPIXEL, dy * SUBPIXEL),
            Action::Scroll(notches) => self.scroll(0, notches * 120, ScrollUnit::Notch120),
        }
    }
}

/// O que se observa depois.
impl Desk {
    /// O que os aplicativos receberam desde a última consulta.
    pub fn seen(&self) -> Vec<Seen> {
        std::mem::take(&mut self.state().seen)
    }

    /// O que os aplicativos veem pressionado agora.
    pub fn pressed(&self) -> Vec<Held> {
        self.state().pressed.clone()
    }

    /// Ponteiro, em 1/256 de pixel.
    pub fn cursor(&self) -> (i64, i64) {
        self.state().cursor
    }

    /// Um dos monitores.
    pub fn monitor(&self, index: u8) -> Option<Monitor> {
        self.state().monitors.get(usize::from(index)).copied()
    }

    /// Primeira devolução da captura atual ou mais recente. A observação das
    /// solturas de teclas ainda pode continuar depois de liberar o ponteiro.
    pub fn released_at(&self) -> Option<Instant> {
        self.state().released
    }

    /// Se o programa tem uma captura ou uma observação instalada.
    pub fn is_watched(&self) -> bool {
        let state = self.state();
        state.tap.is_some() || state.watch.is_some()
    }
}

/// O que o sistema faz.
impl Desk {
    /// Troca os monitores.
    pub fn set_monitors(&self, monitors: Vec<Monitor>) {
        self.state().monitors = monitors;
    }

    /// Recusa abrir o dispositivo de uma função, ou volta a permitir.
    pub fn refuse(&self, function: Function, error: Option<DeviceError>) {
        let refused = &mut self.state().refused;
        match error {
            Some(error) => refused.insert(function, error),
            None => refused.remove(&function),
        };
    }

    /// Passa a recusar o que o programa aplica, ou volta a aceitar.
    pub fn fail_injection(&self, error: Option<InjectError>) {
        self.state().injection = error;
    }

    /// A próxima aplicação trava por este tempo.
    pub fn stall(&self, time: Duration) {
        self.state().stall = time;
    }

    /// Só o compositor captura: o ensaio da tecla de saída precisa ser feito na janela.
    pub fn rehearse_in_window(&self) {
        self.state().window_only = true;
    }

    /// Finge outro sistema. Sem isto, é um computador com X11.
    pub fn pretend(&self, session: SessionKind) {
        self.state().session = Some(session);
    }

    /// A captura cai ou é devolvida.
    pub fn end_capture(&self, state: TapState) {
        if let Some(tap) = &self.state().tap {
            tap.state(state);
        }
    }

    /// A sessão gráfica é bloqueada ou trocada.
    pub fn change_session(&self) {
        let state = self.state();
        if let Some(tap) = &state.tap {
            tap.state(TapState::Lost(DeviceError::SessionChanged));
        }
        if let Some(watch) = &state.watch {
            watch.session_changed();
        }
    }

    /// Portas para o programa.
    pub fn platform(&self) -> Box<dyn Platform> {
        Box::new(self.clone())
    }

    /// O mesmo computador, usado por um processo novo que pode morrer sem levar os outros.
    pub fn process(&self) -> Self {
        Self {
            state: Arc::clone(&self.state),
            dead: Arc::default(),
        }
    }

    /// Mata o processo que usa esta cópia. O sistema devolve o teclado e o mouse, e o que o processo tinha
    /// pressionado continua assim.
    pub fn kill(&self) {
        let mut state = self.state();
        self.dead.store(true, Ordering::Relaxed);
        state.tap = None;
        state.watch = None;
    }
}

impl Platform for Desk {
    fn diagnosis(&self) -> Box<dyn Diagnosis> {
        Box::new(self.clone())
    }

    fn capture(&self) -> Result<Box<dyn Capture>, DeviceError> {
        match self.state().refused.get(&Function::Control) {
            Some(error) => Err(*error),
            None => Ok(Box::new(self.clone())),
        }
    }

    fn injector(&self, _: &Cancel) -> Result<Box<dyn Injector>, DeviceError> {
        match self.state().refused.get(&Function::Receive) {
            Some(error) => Err(*error),
            None => Ok(Box::new(self.clone())),
        }
    }

    fn local_watch(&self) -> Result<Box<dyn LocalWatch>, DeviceError> {
        Ok(Box::new(Watch(self.clone())))
    }
}

impl Diagnosis for Desk {
    fn session(&self) -> SessionKind {
        self.state().session.unwrap_or(SessionKind::X11)
    }

    fn check(&self, function: Function) -> Capability {
        let refused = self.state().refused.contains_key(&function);
        Capability {
            function,
            availability: if refused {
                Availability::Denied
            } else {
                Availability::Granted
            },
            backend: Some(Backend::Simulated),
            limitations: Vec::new(),
            help: refused.then_some("O computador simulado está recusando este recurso."),
        }
    }

    fn request(&self, function: Function) -> Capability {
        self.refuse(function, None);
        self.check(function)
    }
}

impl Capture for Desk {
    fn start(&mut self, options: CaptureOptions, tap: Arc<dyn Tap>) -> Result<(), DeviceError> {
        let mut state = self.state();
        if self.dead.load(Ordering::Relaxed)
            || (options.purpose == Purpose::Rehearsal && state.window_only)
        {
            return Err(DeviceError::Unsupported);
        }
        tap.state(TapState::Engaged);
        state.released = None;
        state.tap = Some(tap);
        Ok(())
    }

    fn is_neutral(&mut self) -> bool {
        self.state().physical.is_empty()
    }

    fn release(&mut self) {
        self.state().released.get_or_insert_with(Instant::now);
    }

    fn stop(&mut self) {
        self.state().tap = None;
    }
}

impl Injector for Desk {
    fn repeat(&self) -> RepeatOwner {
        RepeatOwner::System
    }

    fn key(&mut self, key: KeyUsage, phase: Phase, _: bool) -> Result<(), InjectError> {
        let mut state = self.applying()?;
        state.deliver(Held::Key(key), phase);
        Ok(())
    }

    fn button(&mut self, button: u8, phase: Phase) -> Result<(), InjectError> {
        let mut state = self.applying()?;
        state.deliver(Held::Button(button), phase);
        Ok(())
    }

    fn move_by(&mut self, dx: i64, dy: i64) -> Result<(), InjectError> {
        let mut state = self.applying()?;
        state.shift(dx, dy);
        Ok(())
    }

    fn move_to(&mut self, monitor: u8, x: u32, y: u32) -> Result<(), InjectError> {
        let mut state = self.applying()?;
        let at = state.monitors.get(usize::from(monitor)).copied();
        let (x, y) = denormalize(&at.ok_or(InjectError::Rejected)?, x, y);
        let subpixels = |v: f64| (v * f64::from(SUBPIXEL)).round() as i64;
        state.cursor = (subpixels(x), subpixels(y));
        Ok(())
    }

    fn scroll(&mut self, dx: i32, dy: i32, unit: ScrollUnit) -> Result<(), InjectError> {
        let mut state = self.applying()?;
        state.seen.push(Seen::Scroll(dx, dy, unit));
        Ok(())
    }

    fn held_locally(&mut self, key: KeyUsage) -> Option<bool> {
        Some(self.state().physical.contains(&Held::Key(key)))
    }

    fn monitors(&mut self) -> Vec<Monitor> {
        self.state().monitors.clone()
    }
}

/// Observação local. É outro tipo porque `stop` tem outro significado aqui.
struct Watch(Desk);

impl LocalWatch for Watch {
    fn start(&mut self, sink: Arc<dyn LocalSink>) -> Result<(), DeviceError> {
        self.0.state().watch = Some(sink);
        Ok(())
    }

    fn stop(&mut self) {
        self.0.state().watch = None;
    }
}
