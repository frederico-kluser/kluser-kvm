//! Lado que recebe: aplica só o que está autorizado e solta tudo o que pressionou.
//!
//! [`Receiver`] vive no processo mínimo que opera a entrada. Ele guarda apenas as teclas e botões
//! que ele mesmo pressionou, tem prazo próprio e não precisa de mensagem final para limpar.
//! [`Health`] roda dos dois lados e transforma silêncio, atraso ou meia conexão em encerramento.

#![forbid(unsafe_code)]

mod health;
mod held;

pub use health::{Health, HealthConfig, PeerProgress, Stall};
pub use held::Released;

use std::time::Duration;

use held::HeldSet;
use kkvm_input_flow::{FlowError, Inbound, InboundLimits, Step};
use kkvm_platform::{Held, InjectError, Injector, RepeatOwner};
use kkvm_wire::{Body, KeyUsage, Lane, Packet, Phase, PointerMode, StopReason, WireError};

/// Instante monotônico, medido desde uma origem qualquer.
pub type Time = Duration;

/// Prazos de quem recebe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Tempo sem progresso válido até soltar tudo por conta própria.
    pub leash: Duration,
    /// Sem notícia recente do par, uma tecla mantida para de repetir antes mesmo do prazo final.
    pub repeat_freshness: Duration,
    /// Retenção de movimento adiantado.
    pub flow: InboundLimits,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            leash: Duration::from_millis(500),
            repeat_freshness: Duration::from_millis(250),
            flow: InboundLimits::default(),
        }
    }
}

/// Contagens agregadas. Nunca incluem quais teclas foram usadas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    /// Transições aceitas pelo sistema.
    pub edges: u64,
    /// Movimentos aceitos pelo sistema.
    pub moves: u64,
    /// Teclas ou botões sem equivalente neste sistema.
    pub unmapped: u64,
    /// Cliques ignorados por pertencerem a uma geometria que já não vale.
    pub off_target: u64,
    /// Extensões opcionais ignoradas.
    pub ignored: u64,
}

/// Situação do receptor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Aplicando entrada.
    Open,
    /// Encerrado. Não reabre: uma nova sessão cria outro receptor.
    Closed(StopReason),
}

/// O que um pacote pediu além de entrada, para quem coordena a sessão.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    /// Só entrada, já aplicada.
    None,
    /// Corpo que não é entrada.
    Control(Body),
}

/// Aplica a entrada de uma única geração.
#[derive(Debug)]
pub struct Receiver<I: Injector> {
    injector: I,
    inbound: Inbound,
    held: HeldSet,
    limits: Limits,
    status: Status,
    /// Se a entrada já pode ser aplicada.
    admitted: bool,
    /// Último progresso válido conhecido.
    fresh_at: Time,
    repeating: Option<(KeyUsage, Time)>,
    counters: Counters,
    released: Released,
}

/// Um pacote gera no máximo uma transição, o movimento até a âncora e as amostras retidas.
const MAX_STEPS: usize = 12;

struct Steps {
    items: [Option<Step>; MAX_STEPS],
    len: usize,
}

impl Steps {
    fn new() -> Self {
        Self {
            items: [None; MAX_STEPS],
            len: 0,
        }
    }

    fn push(&mut self, step: Step) {
        if let Some(slot) = self.items.get_mut(self.len) {
            *slot = Some(step);
            self.len += 1;
        }
    }
}

impl<I: Injector> Receiver<I> {
    /// Abre com nada pressionado. A autorização já foi conferida por quem chama.
    pub fn open(
        generation: u32,
        mode: PointerMode,
        injector: I,
        limits: Limits,
        now: Time,
    ) -> Self {
        Self {
            injector,
            inbound: Inbound::new(generation, mode, limits.flow),
            held: HeldSet::default(),
            limits,
            status: Status::Open,
            admitted: true,
            fresh_at: now,
            repeating: None,
            counters: Counters::default(),
            released: Released::default(),
        }
    }

    /// Acompanha a via confiável sem admitir entrada. Qualquer transição ou movimento antes de
    /// [`Receiver::activate`] encerra.
    pub fn waiting(generation: u32, injector: I, limits: Limits, now: Time) -> Self {
        let mut receiver = Self::open(generation, PointerMode::Relative, injector, limits, now);
        receiver.admitted = false;
        receiver
    }

    /// Passa a admitir entrada, no modo combinado. O prazo sem progresso começa a contar aqui.
    pub fn activate(&mut self, mode: PointerMode, now: Time) {
        if !self.admitted {
            self.inbound.set_mode(mode);
            self.admitted = true;
            self.fresh_at = now;
        }
    }

    /// Situação atual.
    pub fn status(&self) -> Status {
        self.status
    }

    /// Contagens agregadas.
    pub fn counters(&self) -> Counters {
        self.counters
    }

    /// Progresso a devolver no pulso: transição, movimento e prova da via confiável.
    pub fn progress(&self) -> (u32, u32, u32) {
        (
            self.inbound.edge_applied(),
            self.inbound.motion_applied(),
            self.inbound.sync_seen(),
        )
    }

    /// O que a limpeza soltou até agora, inclusive quando foi este receptor que decidiu encerrar.
    pub fn released(&self) -> Released {
        self.released
    }

    /// Assume o que uma sessão anterior deixou pressionado, para [`Receiver::close`] soltar.
    pub fn adopt(&mut self, held: impl IntoIterator<Item = Held>) {
        for item in held {
            self.held.insert(item);
        }
    }

    /// Quantas teclas e botões remotos estão pressionados.
    pub fn held_count(&self) -> usize {
        self.held.len()
    }

    /// Adaptador em uso.
    pub fn injector(&mut self) -> &mut I {
        &mut self.injector
    }

    /// Troca a geometria vigente no modo absoluto.
    pub fn set_geometry(&mut self, geometry: u16) {
        self.inbound.set_geometry(geometry);
    }

    /// Notícia da supervisão: o último progresso válido aconteceu há `age`. Uma notícia mais velha
    /// que a anterior não estende nada.
    pub fn alive(&mut self, now: Time, age: Duration) {
        self.fresh_at = self.fresh_at.max(now.saturating_sub(age));
    }

    /// Processa um pacote. Qualquer violação encerra e solta tudo.
    pub fn packet(&mut self, now: Time, lane: Lane, bytes: &[u8]) -> Result<Notice, StopReason> {
        self.tick(now)?;
        let packet = match Packet::decode(bytes) {
            Ok(packet) => packet,
            Err(e) if e.is_ignorable() => {
                self.counters.ignored += 1;
                return Ok(Notice::None);
            }
            Err(WireError::Version(_)) => return Err(self.fail(StopReason::Incompatible)),
            Err(_) => return Err(self.fail(StopReason::Protocol)),
        };
        if packet.body.lane() != lane || lane == Lane::Health {
            return Err(self.fail(StopReason::Protocol));
        }
        if let Body::Stop { reason } = packet.body {
            return Err(self.fail(reason));
        }
        if !self.admitted && (packet.body.is_edge() || lane == Lane::Motion) {
            return Err(self.fail(StopReason::Protocol));
        }
        let mut steps = Steps::new();
        let result = match lane {
            Lane::Input => self.inbound.input(&packet, &mut |s| steps.push(s)),
            _ => self.inbound.motion(now, &packet, &mut |s| steps.push(s)),
        };
        // O que veio antes da violação já estava em ordem, mas nada é aplicado depois dela.
        if result.is_err() {
            return Err(self.fail(StopReason::Protocol));
        }
        for step in steps.items.into_iter().flatten() {
            self.apply(now, step)?;
        }
        if steps.len > 0 && self.injector.flush().is_err() {
            return Err(self.fail(StopReason::InjectionLost));
        }
        Ok(match packet.body {
            body if body.is_edge() || body.lane() == Lane::Motion => Notice::None,
            Body::Sync { .. } => Notice::None,
            body => Notice::Control(body),
        })
    }

    /// Cobra prazos e repete a tecla mantida, quando isso cabe a quem recebe.
    pub fn tick(&mut self, now: Time) -> Result<(), StopReason> {
        if let Status::Closed(reason) = self.status {
            return Err(reason);
        }
        // Sem entrada admitida não há nada pressionado, e quem coordena cobra os próprios prazos.
        if self.admitted && now >= self.fresh_at + self.limits.leash {
            return Err(self.fail(StopReason::Timeout));
        }
        match self.inbound.check(now) {
            Ok(()) => {}
            Err(FlowError::MissingEdge) => return Err(self.fail(StopReason::Timeout)),
            Err(_) => return Err(self.fail(StopReason::Protocol)),
        }
        self.repeat(now)
    }

    /// Próximo instante em que [`Receiver::tick`] pode agir.
    pub fn next_deadline(&self) -> Time {
        if !self.admitted {
            return Time::MAX;
        }
        let leash = self.fresh_at + self.limits.leash;
        self.repeating.map_or(leash, |(_, at)| at.min(leash))
    }

    /// Tecla física deste computador. Se ela conflita com uma pressão remota, o controle volta a
    /// quem está aqui e a tecla dessa pessoa não é solta.
    pub fn local_key(&mut self, key: KeyUsage, phase: Phase) -> Result<(), StopReason> {
        if self.status == Status::Open && phase == Phase::Down && self.held.contains(Held::Key(key))
        {
            self.held.remove(Held::Key(key));
            return Err(self.fail(StopReason::LocalConflict));
        }
        Ok(())
    }

    /// Encerra e solta, em ordem inversa, apenas o que este receptor pressionou. O que o sistema
    /// recusar continua registrado: chamar de novo tenta outra vez, e só isso.
    pub fn close(&mut self, reason: StopReason) -> Released {
        if self.status == Status::Open {
            self.status = Status::Closed(reason);
        }
        self.repeating = None;
        let (mut done, mut stuck) = (HeldSet::default(), HeldSet::default());
        let mut kept = 0;
        while let Some(held) = self.held.pop() {
            // Outra pessoa pode estar segurando a mesma tecla no teclado físico.
            if let Held::Key(key) = held
                && self.injector.held_locally(key) == Some(true)
            {
                kept += 1;
                continue;
            }
            let pile = match self.injector.hold(held, Phase::Up) {
                Ok(()) => &mut done,
                Err(_) => &mut stuck,
            };
            pile.insert(held);
        }
        if done.len() > 0 && self.injector.flush().is_err() {
            // Nada garante que as solturas chegaram.
            while let Some(held) = done.pop() {
                stuck.insert(held);
            }
        }
        let released = Released {
            released: done.len() as u32,
            kept,
            failed: stuck.len() as u32,
        };
        while let Some(held) = stuck.pop() {
            self.held.insert(held);
        }
        self.released.released += released.released;
        self.released.kept += released.kept;
        self.released.failed = released.failed;
        released
    }

    fn fail(&mut self, reason: StopReason) -> StopReason {
        self.close(reason);
        match self.status {
            Status::Closed(first) => first,
            Status::Open => reason,
        }
    }

    fn apply(&mut self, now: Time, step: Step) -> Result<(), StopReason> {
        let result = match step {
            Step::MoveBy { dx, dy } => {
                self.counters.moves += 1;
                self.injector.move_by(dx, dy)
            }
            Step::MoveTo { monitor, x, y } => {
                self.counters.moves += 1;
                self.injector.move_to(monitor, x, y)
            }
            Step::Scroll {
                on_target: false, ..
            } => {
                self.counters.off_target += 1;
                Ok(())
            }
            Step::Scroll { dx, dy, unit, .. } => {
                self.counters.edges += 1;
                self.injector.scroll(dx, dy, unit)
            }
            Step::Button {
                button,
                phase: Phase::Down,
                on_target,
            } => {
                if !on_target {
                    self.counters.off_target += 1;
                    return Ok(());
                }
                return self.press(now, Held::Button(button));
            }
            Step::Button {
                button,
                phase: Phase::Up,
                ..
            } => {
                return self.unpress(Held::Button(button));
            }
            Step::Key {
                key,
                phase: Phase::Down,
            } => {
                if self.injector.held_locally(key) == Some(true)
                    && !self.held.contains(Held::Key(key))
                {
                    return Err(self.fail(StopReason::LocalConflict));
                }
                return self.press(now, Held::Key(key));
            }
            Step::Key {
                key,
                phase: Phase::Up,
            } => return self.unpress(Held::Key(key)),
        };
        self.outcome(result)
    }

    fn press(&mut self, now: Time, held: Held) -> Result<(), StopReason> {
        if self.held.contains(held) {
            return Ok(());
        }
        // Registrado antes de aplicar: se o sistema falhar no meio, a limpeza tenta soltar.
        if !self.held.insert(held) {
            return Err(self.fail(StopReason::Overload));
        }
        let result = self.injector.hold(held, Phase::Down);
        if result == Err(InjectError::Unmapped) {
            self.held.remove(held);
            self.counters.unmapped += 1;
            return Ok(());
        }
        self.outcome(result)?;
        self.counters.edges += 1;
        if let (Held::Key(key), RepeatOwner::Receiver { delay, .. }) =
            (held, self.injector.repeat())
            && repeats(key)
        {
            self.repeating = Some((key, now + delay));
        }
        Ok(())
    }

    fn unpress(&mut self, held: Held) -> Result<(), StopReason> {
        if let Held::Key(key) = held
            && self.repeating.is_some_and(|(k, _)| k == key)
        {
            self.repeating = None;
        }
        if !self.held.remove(held) {
            return Ok(());
        }
        let result = self.injector.hold(held, Phase::Up);
        if result.is_err() {
            // Continua registrada para a limpeza final tentar outra vez.
            self.held.insert(held);
        }
        self.counters.edges += 1;
        self.outcome(result)
    }

    fn outcome(&mut self, result: Result<(), InjectError>) -> Result<(), StopReason> {
        match result {
            Ok(()) => Ok(()),
            Err(InjectError::Unmapped) => {
                self.counters.unmapped += 1;
                Ok(())
            }
            Err(InjectError::Rejected | InjectError::Partial | InjectError::Lost) => {
                Err(self.fail(StopReason::InjectionLost))
            }
        }
    }

    fn repeat(&mut self, now: Time) -> Result<(), StopReason> {
        let (Some((key, at)), RepeatOwner::Receiver { interval, .. }) =
            (self.repeating, self.injector.repeat())
        else {
            return Ok(());
        };
        if now < at {
            return Ok(());
        }
        // Atrasos não viram rajada: no máximo uma repetição por chamada.
        self.repeating = Some((key, now + interval));
        if now.saturating_sub(self.fresh_at) >= self.limits.repeat_freshness {
            return Ok(());
        }
        let result = self.injector.key(key, Phase::Down, true);
        self.outcome(result)
    }
}

impl<I: Injector> Drop for Receiver<I> {
    fn drop(&mut self) {
        // Última rede: descartar um receptor nunca deixa tecla presa.
        self.close(StopReason::ProcessLost);
    }
}

/// Modificadores e teclas de trava não repetem.
fn repeats(key: KeyUsage) -> bool {
    const LOCKS: [u16; 3] = [0x39, 0x47, 0x53];
    key.page == KeyUsage::KEYBOARD_PAGE && !key.is_modifier() && !LOCKS.contains(&key.usage)
}
