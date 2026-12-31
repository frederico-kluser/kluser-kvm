use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use kkvm_guard::Captured;
use kkvm_ipc::{Event, Opening, Order, Tally};
use kkvm_platform::{
    DeviceError, Held, InjectError, Injector, KeyUsage, Limitation, LocalSink, LocalWatch, Monitor,
    Phase, RepeatOwner, ScrollUnit, Verdict,
};
use kkvm_receiver::{Limits, Notice, PeerProgress, Receiver, Released, Time};
use kkvm_wire::{Body, Lane, PointerMode, StopReason};

use crate::devices::Devices;
use crate::line::{Inbox, Input, Outbox};
use crate::talk::Talk;
use crate::vitals::Stakes;
use crate::{End, Side};

/// Cadência com que se olha se os monitores mudaram.
const LOOK_EVERY: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// Conversando. Nada pode ser aplicado.
    Waiting,
    /// Aplicando.
    Active,
    Gone,
}

/// Quem recebe.
pub(crate) struct Receive {
    talk: Talk,
    receiver: Receiver<Hands>,
    stage: Stage,
    /// Modo pedido pelo par.
    asked: Option<PointerMode>,
    /// O painel não tem mais nada a perguntar à pessoa daqui.
    admitted: bool,
    /// A aplicação de entrada está aberta.
    prepared: bool,
    watch: Option<Box<dyn LocalWatch>>,
    limitations: Vec<Limitation>,
    stopped: Arc<AtomicBool>,
    geometry: u16,
    monitors: Vec<Monitor>,
    look_at: Time,
    /// Ausente em sessões só de vídeo. Encerrar cancela diálogos pendentes.
    devices: Option<Devices>,
}

impl Receive {
    pub fn new(
        opening: Opening,
        inbox: Inbox,
        devices: Option<Devices>,
        seed: u64,
        out: &Outbox,
    ) -> Self {
        let stopped = Arc::new(AtomicBool::new(false));
        if let Some(devices) = &devices {
            devices.receive(Arc::new(Local {
                key: opening.key,
                inbox,
                stopped: Arc::clone(&stopped),
            }));
        } else {
            // O painel pode iniciar vídeo. A entrada continua fechada.
            out.send(Event::Prepared(Vec::new()));
        }
        let hands = Hands {
            inner: None,
            out: out.clone(),
        };
        Self {
            talk: Talk::new(opening.generation, seed),
            receiver: Receiver::waiting(opening.generation, hands, Limits::default(), Time::ZERO),
            stage: Stage::Waiting,
            asked: None,
            admitted: false,
            prepared: false,
            watch: None,
            limitations: Vec::new(),
            stopped,
            geometry: 0,
            monitors: Vec::new(),
            look_at: Time::ZERO,
            devices,
        }
    }

    fn order(&mut self, now: Time, order: Order, out: &Outbox) -> Result<(), End> {
        match order {
            Order::Stop(reason) => Err(reason.into()),
            Order::Packet(lane, bytes) => self.packet(now, lane, &bytes.0, out),
            Order::Admit if self.devices.is_some() => {
                self.admitted = true;
                self.activate(now, out)
            }
            Order::Say(body @ Body::Video(_)) => {
                self.talk.say(body, out);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn packet(&mut self, now: Time, lane: Lane, bytes: &[u8], out: &Outbox) -> Result<(), End> {
        // A parada física não espera a fila de pacotes na frente dela.
        if self.stopped.load(Ordering::Acquire) {
            return Err(StopReason::ReceiverStop.into());
        }
        let Some(packet) = self.talk.open(lane, bytes)? else {
            return Ok(());
        };
        match packet.body {
            Body::Pulse(pulse) => {
                self.talk.hear_pulse(now, &pulse);
                return Ok(());
            }
            Body::Stop { reason } => return Err(End::by_peer(reason)),
            _ => {}
        }
        match (self.receiver.packet(now, lane, bytes)?, packet.body) {
            (Notice::None, Body::Sync { counter }) => self.talk.hear_sync(now, counter),
            (Notice::None, _) => {}
            (Notice::Control(Body::Activate { mode }), _)
                if self.devices.is_some() && self.asked.is_none() =>
            {
                self.asked = Some(mode);
                if !self.admitted {
                    out.send(Event::Asked);
                }
                self.activate(now, out)?;
            }
            (Notice::Control(body @ Body::Video(_)), _) => out.send(Event::Heard(body)),
            (Notice::Control(_), _) => return Err(StopReason::Protocol.into()),
        }
        Ok(())
    }

    /// Admite a entrada quando o par pediu, a pessoa daqui já decidiu tudo e a aplicação está pronta.
    fn activate(&mut self, now: Time, out: &Outbox) -> Result<(), End> {
        let ready = self.admitted && self.prepared && self.stage == Stage::Waiting;
        let Some(mode) = self.asked.filter(|_| ready) else {
            return Ok(());
        };
        if mode == PointerMode::Absolute && self.monitors.is_empty() {
            return Err(StopReason::Incompatible.into());
        }
        self.receiver.activate(mode, now);
        self.stage = Stage::Active;
        self.talk.say(Body::Activated { mode }, out);
        out.send(Event::Active);
        Ok(())
    }

    /// Informa os monitores quando mudam. A geometria anterior deixa de valer antes de a nova sair.
    fn look(&mut self, out: &Outbox) {
        let monitors = self.receiver.injector().monitors();
        if monitors == self.monitors {
            return;
        }
        self.geometry = self.geometry.wrapping_add(1).max(1);
        self.receiver.set_geometry(self.geometry);
        for monitor in &monitors {
            let body = Body::Geometry {
                geometry: self.geometry,
                count: monitors.len() as u8,
                monitor: *monitor,
            };
            self.talk.say(body, out);
            out.send(Event::Heard(body));
        }
        self.monitors = monitors;
    }
}

impl Side for Receive {
    fn captured(&mut self, _: Captured, _: &Outbox) {}

    fn input(&mut self, now: Time, input: Input, out: &Outbox) -> Result<(), End> {
        if self.stage == Stage::Gone {
            return Ok(());
        }
        match input {
            Input::Order(order) => self.order(now, order, out),
            Input::Stalled | Input::Orphaned => Err(StopReason::ProcessLost.into()),
            Input::LocalStop => Err(StopReason::ReceiverStop.into()),
            Input::SessionChanged => Err(End {
                device: Some(DeviceError::SessionChanged),
                ..StopReason::SessionChanged.into()
            }),
            Input::LocalKey(key, phase) => Ok(self.receiver.local_key(key, phase)?),
            Input::Watch(Ok(watch)) => {
                self.watch = Some(watch);
                Ok(())
            }
            Input::Watch(Err(_)) => {
                self.limitations.push(Limitation::StopByButton);
                Ok(())
            }
            Input::Injector(Ok(injector)) => {
                // A observação e a aplicação podem dizer a mesma coisa.
                for limitation in injector.limitations() {
                    if !self.limitations.contains(&limitation) {
                        self.limitations.push(limitation);
                    }
                }
                self.receiver.injector().inner = Some(injector);
                self.prepared = true;
                self.look(out);
                out.send(Event::Prepared(std::mem::take(&mut self.limitations)));
                self.activate(now, out)
            }
            Input::Injector(Err(error)) => Err(End {
                device: Some(error),
                ..StopReason::InjectionLost.into()
            }),
            Input::Capture(..) => Ok(()),
        }
    }

    fn tick(&mut self, now: Time, out: &Outbox) -> Result<(), End> {
        if self.stage == Stage::Gone {
            return Ok(());
        }
        let (edge, motion, _) = self.receiver.progress();
        self.talk.tick(now, PeerProgress { edge, motion }, out)?;
        self.receiver.alive(now, self.talk.age(now));
        self.receiver.tick(now)?;
        if self.prepared && now >= self.look_at {
            self.look_at = now + LOOK_EVERY;
            self.look(out);
        }
        Ok(())
    }

    fn leave(&mut self, end: End, out: &Outbox) {
        if self.stage == Stage::Gone {
            return;
        }
        self.stage = Stage::Gone;
        self.receiver.close(end.reason);
        if !end.by_peer {
            self.talk.say(Body::Stop { reason: end.reason }, out);
        }
        let (counters, cleanup) = (self.receiver.counters(), self.receiver.released());
        let mut ending = end.ending(Tally {
            edges: counters.edges,
            moves: counters.moves,
            unmapped: counters.unmapped,
        });
        ending.released = cleanup.released;
        ending.kept = cleanup.kept;
        ending.failed = cleanup.failed;
        out.send(Event::Ended(ending));
        if let Some(mut watch) = self.watch.take() {
            watch.stop();
        }
    }

    fn deadline(&self, _: Time) -> Time {
        self.receiver.next_deadline().min(self.talk.deadline())
    }

    fn stakes(&self) -> Stakes {
        match self.stage {
            Stage::Waiting if self.devices.is_none() => Stakes::All,
            Stage::Active => Stakes::All,
            Stage::Waiting | Stage::Gone => Stakes::None,
        }
    }

    fn done(&self) -> bool {
        self.stage == Stage::Gone
    }
}

/// Solta o que uma sessão anterior deixou pressionado. Com uma janela de administrador na frente, o Windows
/// recusa até a soltura: insiste enquanto `wait` deixar.
pub(crate) fn release(
    injector: Box<dyn Injector>,
    held: Vec<Held>,
    out: &Outbox,
    mut wait: impl FnMut() -> bool,
) -> Released {
    let hands = Hands {
        inner: Some(injector),
        out: out.clone(),
    };
    let mut receiver = Receiver::waiting(0, hands, Limits::default(), Time::ZERO);
    receiver.adopt(held);
    receiver.close(StopReason::ProcessLost);
    while receiver.held_count() > 0 && wait() {
        receiver.close(StopReason::ProcessLost);
    }
    receiver.released()
}

/// Aplicação de entrada, com um diário fora deste processo.
///
/// O painel sabe o que está pressionado antes de o sistema saber. Se este processo morrer no meio, outro solta.
pub(crate) struct Hands {
    inner: Option<Box<dyn Injector>>,
    out: Outbox,
}

impl Hands {
    fn journal(&mut self, held: Held, phase: Phase) -> Result<(), InjectError> {
        let inner = self.inner.as_mut().ok_or(InjectError::Lost)?;
        if phase == Phase::Down {
            self.out.send(Event::Holding(held, true));
        }
        let result = inner.hold(held, phase);
        if (phase == Phase::Up && result.is_ok()) || result == Err(InjectError::Unmapped) {
            self.out.send(Event::Holding(held, false));
        }
        result
    }

    fn with(
        &mut self,
        apply: impl FnOnce(&mut dyn Injector) -> Result<(), InjectError>,
    ) -> Result<(), InjectError> {
        apply(&mut **self.inner.as_mut().ok_or(InjectError::Lost)?)
    }
}

impl Injector for Hands {
    fn repeat(&self) -> RepeatOwner {
        self.inner
            .as_ref()
            .map_or(RepeatOwner::System, |i| i.repeat())
    }

    fn key(&mut self, key: KeyUsage, phase: Phase, repeat: bool) -> Result<(), InjectError> {
        if repeat {
            return self.with(|i| i.key(key, phase, true));
        }
        self.journal(Held::Key(key), phase)
    }

    fn button(&mut self, button: u8, phase: Phase) -> Result<(), InjectError> {
        self.journal(Held::Button(button), phase)
    }

    fn move_by(&mut self, dx: i64, dy: i64) -> Result<(), InjectError> {
        self.with(|i| i.move_by(dx, dy))
    }

    fn move_to(&mut self, monitor: u8, x: u32, y: u32) -> Result<(), InjectError> {
        self.with(|i| i.move_to(monitor, x, y))
    }

    fn scroll(&mut self, dx: i32, dy: i32, unit: ScrollUnit) -> Result<(), InjectError> {
        self.with(|i| i.scroll(dx, dy, unit))
    }

    fn flush(&mut self) -> Result<(), InjectError> {
        self.with(|i| i.flush())
    }

    fn held_locally(&mut self, key: KeyUsage) -> Option<bool> {
        self.inner.as_mut()?.held_locally(key)
    }

    fn monitors(&mut self) -> Vec<Monitor> {
        self.inner.as_mut().map_or_else(Vec::new, |i| i.monitors())
    }
}

/// Teclado físico de quem recebe.
struct Local {
    key: KeyUsage,
    inbox: Inbox,
    stopped: Arc<AtomicBool>,
}

impl LocalSink for Local {
    fn key(&self, key: KeyUsage, phase: Phase) -> Verdict {
        if key != self.key {
            self.inbox.try_put(Input::LocalKey(key, phase));
            return Verdict::Pass;
        }
        if phase == Phase::Down {
            self.stop();
        }
        Verdict::Swallow
    }

    fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        self.inbox.try_put(Input::LocalStop);
    }

    fn session_changed(&self) {
        self.inbox.try_put(Input::SessionChanged);
    }
}
