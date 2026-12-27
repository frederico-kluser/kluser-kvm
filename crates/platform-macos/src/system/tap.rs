//! Um tap de sessão na própria thread, e o vigia dele em outra.
//!
//! O sistema entrega cada tecla do computador ao tap e espera a resposta. Se a thread dele travar, só
//! outra thread consegue devolver o teclado, e por isso o vigia existe: ele desliga o tap e o que
//! estava retido é entregue na hora, sem esperar o limite do próprio sistema.

use super::{event, ffi, session, state};
use crate::capture::Input;
use crate::cover::{Cover, Facts};
use crate::diagnosis::Memory;
use crate::keys::KeyEvent;
use kkvm_platform::{DeviceError, Verdict};
use objc2_core_foundation::{
    CFMachPort, CFRetained, CFRunLoop, CFRunLoopSource, CFRunLoopSourceContext,
    kCFRunLoopCommonModes,
};
use objc2_core_graphics::{
    CGError, CGEvent, CGEventTapInformation, CGEventTapLocation, CGEventTapOptions,
    CGEventTapPlacement, CGEventTapProxy, CGEventType, CGGetEventTapList,
};
use std::cell::RefCell;
use std::convert::Infallible;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// Quem ouve um tap. Tudo aqui roda na thread dele.
pub(crate) trait Ear: Send + 'static {
    /// Se um campo de senha em foco encerra a escuta.
    const SECURE_INPUT_ENDS: bool;
    /// O tap está no ar.
    fn engaged(&mut self) {}
    /// Um evento. Devolve se ele deve ser consumido.
    fn hear(&mut self, input: Input, now: Duration) -> Verdict;
    /// O tap caiu e não volta sozinho.
    fn lost(&mut self, reason: DeviceError);
}

type Job<E> = Box<dyn FnOnce(&mut E) + Send>;

/// O que as outras threads alcançam de um tap. Existe antes dele, para nenhum recado se perder.
pub(crate) struct Line<E> {
    mail: Mutex<Vec<Job<E>>>,
    wires: OnceLock<Wires>,
    memory: Arc<Memory>,
    born: Instant,
    /// Teclas comuns que passaram pelo tap.
    seen: AtomicU32,
    /// Quando o evento em andamento chegou, em milissegundos. Zero se não há nenhum.
    entered: AtomicU64,
    over: AtomicBool,
}

struct Wires {
    port: CFRetained<CFMachPort>,
    bell: CFRetained<CFRunLoopSource>,
    run_loop: CFRetained<CFRunLoop>,
}

// SAFETY: são objetos do CoreFoundation, com contagem de referências atômica. As outras threads só
// ligam e desligam o tap, sinalizam a fonte e acordam o laço, que são chamadas feitas para isso.
unsafe impl Send for Wires {}
// SAFETY: idem.
unsafe impl Sync for Wires {}

impl<E: Ear> Line<E> {
    /// Resposta mais lenta que isto é thread travada. O próprio sistema só desliga perto de 1 s.
    const STUCK: Duration = Duration::from_millis(300);

    pub(crate) fn new(memory: Arc<Memory>) -> Arc<Self> {
        Arc::new(Self {
            mail: Mutex::default(),
            wires: OnceLock::new(),
            memory,
            born: Instant::now(),
            seen: AtomicU32::new(0),
            entered: AtomicU64::new(0),
            over: AtomicBool::new(false),
        })
    }

    pub(crate) fn now(&self) -> Duration {
        self.born.elapsed()
    }

    /// Executa na thread do tap, depois do evento em andamento.
    pub(crate) fn tell(&self, job: impl FnOnce(&mut E) + Send + 'static) {
        self.mail
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Box::new(job));
        if let Some(wires) = self.wires.get() {
            wires.bell.signal();
            wires.run_loop.wake_up();
        }
    }

    /// Desliga o tap agora, de qualquer thread, e avisa quem ouve. Só a primeira causa vale.
    pub(crate) fn cut(&self, reason: DeviceError) {
        if self.silence() {
            if reason == DeviceError::Partial {
                self.memory.keyboard(false);
            }
            self.tell(move |ear| ear.lost(reason));
        }
    }

    /// Desliga o tap sem avisar. Devolve falso se ele já estava desligado.
    fn silence(&self) -> bool {
        let first = !self.over.swap(true, Ordering::AcqRel);
        if first && let Some(wires) = self.wires.get() {
            CGEvent::tap_enable(&wires.port, false);
        }
        first
    }

    fn is_over(&self) -> bool {
        self.over.load(Ordering::Acquire)
    }

    fn facts(&self, start: session::Moment) -> Facts {
        let entered = Duration::from_millis(self.entered.load(Ordering::Acquire));
        let stuck = !entered.is_zero() && self.now().saturating_sub(entered) > Self::STUCK;
        let facts = Facts {
            session: session::usable(),
            interrupted: start.interrupted(),
            trusted: ffi::accessibility(),
            secure_input: ffi::secure_input(),
            enabled: !stuck
                && self
                    .wires
                    .get()
                    .is_some_and(|w| CGEvent::tap_is_enabled(&w.port)),
            typing: state::typing(),
            seen: self.seen.load(Ordering::Acquire),
        };
        if E::SECURE_INPUT_ENDS {
            facts
        } else {
            facts.tolerating_secure_input()
        }
    }
}

/// Um tap no ar. Sai ao ser descartado.
pub(crate) struct Tap<E: Ear> {
    line: Arc<Line<E>>,
    /// Fecha quando a thread do tap termina.
    ended: mpsc::Receiver<Infallible>,
    /// Fechar encerra o vigia.
    _watcher: mpsc::Sender<Infallible>,
}

impl<E: Ear> Tap<E> {
    /// Quanto esperar pela thread do tap ao abrir e ao fechar.
    const WAIT: Duration = Duration::from_secs(2);

    /// Abre o tap. Se ele cair, `hand_back` roda na thread do vigia, mesmo com a do tap travada.
    pub(crate) fn open(
        line: Arc<Line<E>>,
        ear: E,
        mask: u64,
        hand_back: impl Fn() + Send + 'static,
    ) -> Result<Self, DeviceError> {
        let start = session::Moment::now();
        let (ready, opened) = mpsc::sync_channel(1);
        let (alive, ended) = mpsc::channel::<Infallible>();
        let (watcher, stop) = mpsc::channel::<Infallible>();
        let spawn = |name: &str, job: Box<dyn FnOnce() + Send>| {
            thread::Builder::new()
                .name(name.into())
                .spawn(job)
                .map_err(|_| DeviceError::Lost)
        };
        let served = Arc::clone(&line);
        spawn(
            "tap",
            Box::new(move || {
                let _alive = alive;
                serve(served, ear, mask, &ready);
            }),
        )?;
        // Descartado em qualquer falha daqui em diante, o que encerra a thread do tap.
        let tap = Self {
            line,
            ended,
            _watcher: watcher,
        };
        opened
            .recv_timeout(Self::WAIT)
            .unwrap_or(Err(DeviceError::Lost))?;
        let watched = Arc::clone(&tap.line);
        spawn(
            "tap-vigia",
            Box::new(move || {
                watch(&watched, start, &stop);
                hand_back();
            }),
        )?;
        Ok(tap)
    }

    pub(crate) fn line(&self) -> &Arc<Line<E>> {
        &self.line
    }
}

impl<E: Ear> Drop for Tap<E> {
    fn drop(&mut self) {
        self.line.silence();
        self.line.tell(|_| {
            if let Some(run_loop) = CFRunLoop::current() {
                run_loop.stop();
            }
        });
        let _ = self.ended.recv_timeout(Self::WAIT);
    }
}

/// Confere a cobertura até ela cair ou a escuta terminar.
fn watch<E: Ear>(line: &Line<E>, start: session::Moment, stop: &mpsc::Receiver<Infallible>) {
    const EVERY: Duration = Duration::from_millis(100);
    let mut cover = Cover::default();
    while !line.is_over() && stop.recv_timeout(EVERY) == Err(RecvTimeoutError::Timeout) {
        let facts = line.facts(start);
        if facts.seen > 0 {
            line.memory.keyboard(true);
        }
        if let Some(reason) = cover.check(facts) {
            line.cut(reason);
        }
    }
}

/// O que os tratadores do sistema recebem. Vive na pilha da thread do tap.
struct Desk<E> {
    ear: RefCell<E>,
    line: Arc<Line<E>>,
}

impl<E: Ear> Desk<E> {
    fn hear(&self, kind: CGEventType, event: &CGEvent) -> Verdict {
        if matches!(
            kind,
            CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput
        ) {
            self.line.cut(DeviceError::Lost);
            return Verdict::Pass;
        }
        if event::is_ours(event) {
            return Verdict::Pass;
        }
        let now = self.line.now();
        let entered = u64::try_from(now.as_millis()).unwrap_or(u64::MAX).max(1);
        self.line.entered.store(entered, Ordering::Release);
        let input = event::read(kind, event);
        if matches!(
            input,
            Input::Key(KeyEvent::Down { .. } | KeyEvent::Up { .. })
        ) {
            self.line.seen.fetch_add(1, Ordering::AcqRel);
        }
        let verdict = match self.ear.try_borrow_mut() {
            Ok(mut ear) => ear.hear(input, now),
            Err(_) => Verdict::Pass,
        };
        self.line.entered.store(0, Ordering::Release);
        verdict
    }

    fn open_mail(&self) {
        loop {
            let jobs = std::mem::take(
                &mut *self
                    .line
                    .mail
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner),
            );
            if jobs.is_empty() {
                return;
            }
            for job in jobs {
                job(&mut self.ear.borrow_mut());
            }
        }
    }
}

fn serve<E: Ear>(
    line: Arc<Line<E>>,
    ear: E,
    mask: u64,
    ready: &mpsc::SyncSender<Result<(), DeviceError>>,
) {
    ffi::be_interactive();
    let desk = Desk {
        ear: RefCell::new(ear),
        line,
    };
    // Descartado antes de `desk`: depois disso o sistema não chama mais os tratadores.
    let wired = match Wired::new(&desk, mask) {
        Ok(wired) => wired,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    if desk.line.is_over() {
        CGEvent::tap_enable(&wired.port, false);
    }
    desk.ear.borrow_mut().engaged();
    let _ = ready.send(Ok(()));
    desk.open_mail();
    CFRunLoop::run();
}

/// Tap e fonte de recados presos ao laço desta thread.
struct Wired {
    port: CFRetained<CFMachPort>,
    bell: CFRetained<CFRunLoopSource>,
}

impl Wired {
    fn new<E: Ear>(desk: &Desk<E>, mask: u64) -> Result<Self, DeviceError> {
        let info = std::ptr::from_ref(desk).cast_mut().cast::<c_void>();
        let mut context = CFRunLoopSourceContext {
            version: 0,
            info,
            retain: None,
            release: None,
            copyDescription: None,
            equal: None,
            hash: None,
            schedule: None,
            cancel: None,
            perform: Some(rung::<E>),
        };
        // SAFETY: o contexto é copiado na chamada, e `info` vive mais do que a fonte.
        let bell = unsafe { CFRunLoopSource::new(None, 0, &mut context) };
        // SAFETY: `heard` só usa `info` como `Desk<E>`, que vive mais do que o tap.
        let port = unsafe {
            CGEvent::tap_create(
                CGEventTapLocation::SessionEventTap,
                CGEventTapPlacement::HeadInsertEventTap,
                CGEventTapOptions::Default,
                mask,
                Some(heard::<E>),
                info,
            )
        };
        let (Some(bell), Some(port)) = (bell, port) else {
            return Err(DeviceError::Permission);
        };
        let wired = Self { port, bell };
        let source = CFMachPort::new_run_loop_source(None, Some(&wired.port), 0);
        let (Some(source), Some(run_loop)) = (source, CFRunLoop::current()) else {
            return Err(DeviceError::Lost);
        };
        if !covers(mask) {
            return Err(DeviceError::Partial);
        }
        // SAFETY: constante exportada pelo sistema.
        let modes = unsafe { kCFRunLoopCommonModes };
        run_loop.add_source(Some(&source), modes);
        run_loop.add_source(Some(&wired.bell), modes);
        let _ = desk.line.wires.set(Wires {
            port: wired.port.clone(),
            bell: wired.bell.clone(),
            run_loop,
        });
        Ok(wired)
    }
}

impl Drop for Wired {
    fn drop(&mut self) {
        self.port.invalidate();
        self.bell.invalidate();
    }
}

/// Se algum tap deste processo ficou com a máscara inteira. Sem permissão, o sistema aceita o tap e
/// retira as teclas dela.
fn covers(mask: u64) -> bool {
    let mut count = 0;
    // SAFETY: sem lista, a chamada só conta.
    unsafe { CGGetEventTapList(0, std::ptr::null_mut(), &mut count) };
    // Folga para taps que outros programas abram entre as duas chamadas.
    let mut taps = Vec::<CGEventTapInformation>::with_capacity(count as usize + 16);
    // SAFETY: a lista tem a capacidade informada, e o tamanho passa a ser o que o sistema preencheu.
    let status = unsafe {
        let status = CGGetEventTapList(taps.capacity() as u32, taps.as_mut_ptr(), &mut count);
        if status == CGError::Success {
            taps.set_len(taps.capacity().min(count as usize));
        }
        status
    };
    let us = i32::try_from(std::process::id()).unwrap_or(0);
    status == CGError::Success
        && taps.iter().any(|tap| {
            tap.tappingProcess == us && tap.enabled && tap.eventsOfInterest & mask == mask
        })
}

unsafe extern "C-unwind" fn heard<E: Ear>(
    _: CGEventTapProxy,
    kind: CGEventType,
    event: NonNull<CGEvent>,
    info: *mut c_void,
) -> *mut CGEvent {
    // SAFETY: `info` é o `Desk` desta thread, vivo enquanto o tap existe, e o evento é válido
    // durante a chamada.
    let (desk, given) = unsafe { (&*info.cast::<Desk<E>>(), event.as_ref()) };
    match catch_unwind(AssertUnwindSafe(|| desk.hear(kind, given))) {
        Ok(Verdict::Swallow) => std::ptr::null_mut(),
        Ok(Verdict::Pass) => event.as_ptr(),
        Err(_) => {
            desk.line.cut(DeviceError::Lost);
            event.as_ptr()
        }
    }
}

unsafe extern "C-unwind" fn rung<E: Ear>(info: *mut c_void) {
    // SAFETY: como em `heard`.
    let desk = unsafe { &*info.cast::<Desk<E>>() };
    if catch_unwind(AssertUnwindSafe(|| desk.open_mail())).is_err() {
        desk.line.cut(DeviceError::Lost);
    }
}
