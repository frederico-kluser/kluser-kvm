use std::sync::Arc;
use std::time::Duration;

use kkvm_guard::{Captured, ExitCause, Gate, Mode, Rehearsal as Proof, Totals};
use kkvm_input_flow::{Edge, Inbound, InboundLimits};
use kkvm_ipc::{Event, Opening, Order, Rehearsal, Tally, Waiting};
use kkvm_platform::{Capture, CaptureOptions, DeviceError, KeyUsage, Phase, Purpose, TapState};
use kkvm_receiver::{PeerProgress, Time};
use kkvm_wire::{Body, Lane, MAX_BUTTON, MAX_SCROLL, PointerMode, StopReason};

use crate::devices::Devices;
use crate::line::{Input, Outbox};
use crate::pointer::{Pointer, Spot};
use crate::talk::Talk;
use crate::vitals::Stakes;
use crate::{End, Side};

/// Consulta de tecla pressionada antes de começar.
const NEUTRAL_POLL: Duration = Duration::from_millis(10);
/// Consulta da cauda de teclas mantidas depois de encerrar.
const TAIL_POLL: Duration = Duration::from_millis(20);
/// O painel desenha o ponteiro no máximo a esta cadência.
const CURSOR_EVERY: Duration = Duration::from_millis(8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// Conversando, sem capturar nada.
    Ready,
    /// Ensaiando a tecla de saída.
    Rehearsing,
    /// Captura pedida. Falta o sistema, a pessoa soltar as teclas ou o par confirmar.
    Arming,
    /// Entrada consumida aqui e enviada.
    Active,
    /// Uso local devolvido. Falta desinstalar a captura.
    Leaving,
    Gone,
}

/// Quem controla.
pub(crate) struct Control {
    gate: Arc<Gate>,
    key: KeyUsage,
    devices: Devices,
    talk: Talk,
    inbound: Inbound,
    stage: Stage,
    capture: Option<Box<dyn Capture>>,
    mode: PointerMode,
    engaged: bool,
    asked: bool,
    accepted: bool,
    /// Última situação informada, para avisar só as mudanças.
    waiting: Option<Waiting>,
    proof: Proof,
    /// O ensaio só pode ser feito na janela do programa.
    in_window: bool,
    at: Totals,
    pointer: Pointer,
    drawn: (Option<Spot>, Time),
    tally: Tally,
}

impl Control {
    pub fn new(opening: Opening, gate: Arc<Gate>, devices: Devices, seed: u64) -> Self {
        Self {
            gate,
            key: opening.key,
            devices,
            talk: Talk::new(opening.generation, seed),
            inbound: Inbound::new(
                opening.generation,
                PointerMode::Relative,
                InboundLimits::default(),
            ),
            stage: Stage::Ready,
            capture: None,
            mode: PointerMode::Relative,
            engaged: false,
            asked: false,
            accepted: false,
            waiting: None,
            proof: Proof::Waiting,
            in_window: false,
            at: Totals::default(),
            pointer: Pointer::default(),
            drawn: (None, Time::ZERO),
            tally: Tally::default(),
        }
    }

    fn open(&self, purpose: Purpose) {
        let options = CaptureOptions {
            purpose,
            exit_key: self.key,
        };
        self.devices.capture(options, Arc::clone(&self.gate));
    }

    fn order(&mut self, now: Time, order: Order, out: &Outbox) -> Result<(), End> {
        match (self.stage, order) {
            (_, Order::Stop(reason)) => return Err(reason.into()),
            (_, Order::Packet(lane, bytes)) => return self.packet(now, lane, &bytes.0, out),
            (_, Order::Sight(sight)) => self.pointer.see(sight),
            (_, Order::Say(body @ Body::Video(_))) => self.talk.say(body, out),
            (Stage::Ready, Order::Rehearse) => {
                if self.gate.rehearse() {
                    self.proof = Proof::Waiting;
                    self.stage = Stage::Rehearsing;
                    self.open(Purpose::Rehearsal);
                }
            }
            (Stage::Ready, Order::Prove) if self.in_window => {
                self.gate.accept_proof();
                out.send(Event::Rehearsal(Rehearsal::Proven));
            }
            (Stage::Ready, Order::Arm(mode)) if self.gate.rehearsal() == Proof::Proven => {
                self.mode = mode;
                self.stage = Stage::Arming;
                self.open(Purpose::Control);
            }
            // Pedido fora de hora, como um segundo clique no mesmo botão.
            _ => {}
        }
        Ok(())
    }

    fn packet(&mut self, now: Time, lane: Lane, bytes: &[u8], out: &Outbox) -> Result<(), End> {
        let Some(packet) = self.talk.open(lane, bytes)? else {
            return Ok(());
        };
        match packet.body {
            Body::Pulse(pulse) => {
                self.talk.hear_pulse(now, &pulse);
                return Ok(());
            }
            Body::Stop { reason } => return Err(End::by_peer(reason)),
            // Quem recebe não controla este computador.
            body if body.is_edge() || lane == Lane::Motion => {
                return Err(StopReason::Protocol.into());
            }
            _ => {}
        }
        self.inbound
            .input(&packet, &mut |_| {})
            .map_err(|_| StopReason::Protocol)?;
        match packet.body {
            Body::Sync { counter } => self.talk.hear_sync(now, counter),
            Body::Activated { mode } if self.asked && !self.accepted => {
                if mode != self.mode {
                    return Err(StopReason::Incompatible.into());
                }
                self.accepted = true;
            }
            body @ (Body::Geometry { .. } | Body::Video(_)) => out.send(Event::Heard(body)),
            _ => return Err(StopReason::Protocol.into()),
        }
        Ok(())
    }

    /// Como a captura aberta terminou, se terminou. Antes de a abertura responder, a resposta seria sobre a
    /// captura anterior.
    fn capture_ended(&self) -> Option<TapState> {
        self.capture.as_ref()?;
        self.gate.capture_ended()
    }

    fn rehearsing(&mut self, out: &Outbox) {
        if let Some(state) = self.capture_ended() {
            self.gate.finish_rehearsal();
            self.close_rehearsal();
            let error = match state {
                TapState::Lost(error) => error,
                _ => DeviceError::Lost,
            };
            out.send(Event::Rehearsal(Rehearsal::Refused(error)));
            return;
        }
        let proof = self.gate.rehearsal();
        if proof == self.proof {
            return;
        }
        self.proof = proof;
        match proof {
            Proof::Waiting => {}
            Proof::Pressed => out.send(Event::Rehearsal(Rehearsal::Pressed)),
            Proof::Proven => {
                self.gate.finish_rehearsal();
                self.close_rehearsal();
                out.send(Event::Rehearsal(Rehearsal::Proven));
            }
        }
    }

    fn close_rehearsal(&mut self) {
        self.stage = Stage::Ready;
        if let Some(mut capture) = self.capture.take() {
            capture.release();
            self.devices.retire(capture);
        }
    }

    /// Só passa a consumir depois que as três partes confirmam: o sistema, a pessoa e o par.
    fn arming(&mut self, out: &Outbox) -> Result<(), End> {
        if let Some(state) = self.capture_ended() {
            return Err(End::capture(state));
        }
        let neutral = self.capture.as_mut().is_some_and(|c| c.is_neutral());
        if self.engaged && neutral && !self.asked {
            self.asked = true;
            self.talk.say(Body::Activate { mode: self.mode }, out);
        }
        let missing = if self.capture.is_none() || !self.engaged {
            Waiting::Capture
        } else if !neutral {
            Waiting::Neutral
        } else if !self.accepted {
            Waiting::Peer
        } else if self.gate.engage() {
            self.talk.flow().set_mode(self.mode);
            self.stage = Stage::Active;
            out.send(Event::Active);
            return Ok(());
        } else {
            let state = self.capture_ended();
            return Err(End::capture(state.unwrap_or(TapState::Disengaged)));
        };
        if self.waiting != Some(missing) {
            self.waiting = Some(missing);
            out.send(Event::Waiting(missing));
        }
        Ok(())
    }

    fn active(&mut self, now: Time, out: &Outbox) -> Result<(), End> {
        match (self.gate.mode(), self.gate.exit_cause()) {
            (Mode::Active, _) => {}
            // O pedido do painel vem logo atrás, com o motivo. Nada mais sai até lá.
            (_, Some(ExitCause::Requested)) => return Ok(()),
            (_, cause) => return Err(self.why(cause)),
        }
        if now >= self.talk.capture_deadline() {
            return Err(StopReason::Timeout.into());
        }
        if self.talk.motion(now, out) {
            self.tally.moves += 1;
        }
        let (spot, at) = (self.pointer.spot(), self.drawn.1);
        if self.mode == PointerMode::Absolute
            && let Some(Spot { x, y, .. }) = spot
            && spot != self.drawn.0
            && now >= at + CURSOR_EVERY
        {
            self.drawn = (spot, now);
            out.send(Event::Cursor(x, y));
        }
        Ok(())
    }

    fn why(&self, cause: Option<ExitCause>) -> End {
        match cause {
            Some(ExitCause::Overload) => StopReason::Overload.into(),
            Some(ExitCause::Supervision) => StopReason::ProcessLost.into(),
            Some(ExitCause::Lost | ExitCause::Disengaged) => End::capture(
                self.capture_ended()
                    .unwrap_or(TapState::Lost(DeviceError::Lost)),
            ),
            Some(ExitCause::ExitKey | ExitCause::Requested) | None => {
                StopReason::ControllerExit.into()
            }
        }
    }

    /// Leva a posição até os totais de um evento.
    fn advance(&mut self, at: Totals) {
        let (dx, dy) = at.since(self.at);
        self.at = at;
        match self.mode {
            PointerMode::Relative => self.talk.flow().move_by(dx, dy),
            PointerMode::Absolute => {
                self.pointer.advance(dx, dy);
                if let Some(spot) = self.pointer.spot() {
                    let Spot {
                        geometry,
                        monitor,
                        x,
                        y,
                    } = spot;
                    self.talk.flow().move_to(geometry, monitor, x, y);
                }
            }
        }
    }

    fn edge(&mut self, edge: Edge, out: &Outbox) {
        self.tally.edges += 1;
        self.talk.edge(edge, out);
    }

    /// Se clicar e rolar esperam por uma imagem em dia. Soltar continua valendo.
    fn blind(&self) -> bool {
        self.pointer.is_blind(self.mode)
    }
}

impl Side for Control {
    fn captured(&mut self, captured: Captured, out: &Outbox) {
        if self.stage != Stage::Active {
            if captured == Captured::Engaged {
                match self.stage {
                    Stage::Rehearsing => out.send(Event::Rehearsal(Rehearsal::Listening)),
                    Stage::Arming => self.engaged = true,
                    _ => {}
                }
            }
            return;
        }
        match captured {
            Captured::Engaged => {}
            Captured::Motion(at) => self.advance(at),
            Captured::Key { key, phase, at } => {
                self.advance(at);
                self.edge(Edge::Key { key, phase }, out);
            }
            Captured::Button { button, phase, at } => {
                self.advance(at);
                if (1..=MAX_BUTTON).contains(&button) && (phase == Phase::Up || !self.blind()) {
                    self.edge(Edge::Button { button, phase }, out);
                }
            }
            Captured::Scroll { dx, dy, unit, at } => {
                self.advance(at);
                if !self.blind() {
                    let limit = |v: i32| v.clamp(-MAX_SCROLL, MAX_SCROLL);
                    let (dx, dy) = (limit(dx), limit(dy));
                    self.edge(Edge::Scroll { dx, dy, unit }, out);
                }
            }
        }
    }

    fn input(&mut self, now: Time, input: Input, out: &Outbox) -> Result<(), End> {
        if matches!(self.stage, Stage::Leaving | Stage::Gone) {
            if let Input::Capture(_, Ok(capture)) = input {
                // Chegou tarde: a sessão já acabou.
                self.devices.retire(capture);
            }
            return Ok(());
        }
        match input {
            Input::Order(order) => return self.order(now, order, out),
            Input::Stalled | Input::Orphaned => return Err(StopReason::ProcessLost.into()),
            Input::Capture(purpose, result) => match (self.stage, purpose, result) {
                (Stage::Rehearsing, Purpose::Rehearsal, Ok(capture)) => {
                    self.capture = Some(capture);
                }
                (Stage::Rehearsing, Purpose::Rehearsal, Err(error)) => {
                    self.gate.finish_rehearsal();
                    self.stage = Stage::Ready;
                    self.in_window = error == DeviceError::Unsupported;
                    out.send(Event::Rehearsal(match error {
                        DeviceError::Unsupported => Rehearsal::InWindow,
                        error => Rehearsal::Refused(error),
                    }));
                }
                (Stage::Arming, Purpose::Control, Ok(capture)) => {
                    out.send(Event::Prepared(capture.limitations()));
                    self.capture = Some(capture);
                }
                (Stage::Arming, Purpose::Control, Err(error)) => {
                    return Err(End::capture(TapState::Lost(error)));
                }
                // Um ensaio que terminou antes de a abertura responder.
                (_, _, Ok(capture)) => self.devices.retire(capture),
                (_, _, Err(_)) => {}
            },
            // Só existem em quem recebe.
            Input::Injector(_)
            | Input::Watch(_)
            | Input::LocalKey(..)
            | Input::LocalStop
            | Input::SessionChanged => {}
        }
        Ok(())
    }

    fn tick(&mut self, now: Time, out: &Outbox) -> Result<(), End> {
        match self.stage {
            Stage::Gone => return Ok(()),
            Stage::Leaving => {
                if self.gate.tail_finished() {
                    if let Some(mut capture) = self.capture.take() {
                        capture.stop();
                    }
                    self.gate.reset();
                    self.stage = Stage::Gone;
                }
                return Ok(());
            }
            Stage::Ready => {}
            Stage::Rehearsing => self.rehearsing(out),
            Stage::Arming => self.arming(out)?,
            Stage::Active => self.active(now, out)?,
        }
        let nothing = PeerProgress { edge: 0, motion: 0 };
        Ok(self.talk.tick(now, nothing, out)?)
    }

    fn leave(&mut self, end: End, out: &Outbox) {
        if matches!(self.stage, Stage::Leaving | Stage::Gone) {
            return;
        }
        // Antes de qualquer outra coisa, o teclado e o mouse voltam para quem está aqui.
        self.gate.disengage(ExitCause::Requested);
        self.gate.finish_rehearsal();
        if let Some(capture) = &mut self.capture {
            capture.release();
        }
        self.stage = Stage::Leaving;
        self.tally.unmapped = self.gate.unmapped_count().into();
        if !end.by_peer {
            self.talk.say(Body::Stop { reason: end.reason }, out);
        }
        out.send(Event::Ended(end.ending(self.tally)));
    }

    fn deadline(&self, now: Time) -> Time {
        let own = match self.stage {
            Stage::Arming => now + NEUTRAL_POLL,
            Stage::Leaving | Stage::Gone => return now + TAIL_POLL,
            Stage::Active => self.talk.next_motion_at().min(self.talk.capture_deadline()),
            Stage::Ready | Stage::Rehearsing => Time::MAX,
        };
        own.min(self.talk.deadline())
    }

    fn stakes(&self) -> Stakes {
        match self.stage {
            Stage::Arming | Stage::Active => Stakes::All,
            Stage::Rehearsing | Stage::Leaving => Stakes::Main,
            Stage::Ready | Stage::Gone => Stakes::None,
        }
    }

    fn done(&self) -> bool {
        self.stage == Stage::Gone
    }
}
