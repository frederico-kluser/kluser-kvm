use std::time::Duration;

use kkvm_wire::{Anchor, Body, KeyUsage, Packet, Phase, PointerMode, ScrollUnit};

use crate::Time;

/// Limites de retenção de quem recebe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InboundLimits {
    /// Tempo máximo esperando a transição citada por um movimento adiantado.
    pub missing_edge: Duration,
}

impl Default for InboundLimits {
    fn default() -> Self {
        Self {
            missing_edge: Duration::from_millis(250),
        }
    }
}

/// Quantas transições futuras distintas podem ter uma amostra guardada.
const FUTURE_SLOTS: usize = 8;

/// Ação a aplicar, já na ordem correta.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Deslocar em 1/256 de pixel.
    MoveBy { dx: i64, dy: i64 },
    /// Ir a um ponto normalizado de um monitor.
    MoveTo { monitor: u8, x: u32, y: u32 },
    /// Tecla.
    Key { key: KeyUsage, phase: Phase },
    /// Botão. `on_target` é falso quando a posição pertence a uma geometria que já não vale: soltar
    /// continua seguro, pressionar não.
    Button {
        button: u8,
        phase: Phase,
        on_target: bool,
    },
    /// Rolagem, com o mesmo significado de `on_target`.
    Scroll {
        dx: i32,
        dy: i32,
        unit: ScrollUnit,
        on_target: bool,
    },
}

/// Violação que encerra a sessão.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlowError {
    /// Pacote de outra geração.
    Generation,
    /// Lacuna, repetição ou inversão na via confiável.
    Sequence,
    /// Âncora ou movimento de um modo diferente do combinado, ou corpo na via errada.
    Mode,
    /// A transição citada por um movimento não chegou no prazo.
    MissingEdge,
}

impl std::fmt::Display for FlowError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Generation => "pacote de outra geração",
            Self::Sequence => "sequência quebrada na via confiável",
            Self::Mode => "corpo incompatível com o modo ou com a via",
            Self::MissingEdge => "transição não chegou no prazo",
        })
    }
}

impl std::error::Error for FlowError {}

#[derive(Clone, Copy, Debug)]
enum Point {
    Relative {
        x: i64,
        y: i64,
    },
    Absolute {
        geometry: u16,
        monitor: u8,
        x: u32,
        y: u32,
    },
}

#[derive(Clone, Copy, Debug)]
struct Sample {
    edge: u32,
    seq: u32,
    point: Point,
    /// Quando a primeira amostra desta transição chegou.
    since: Time,
}

/// Lado que recebe: devolve ações em ordem e ignora o que já foi aplicado.
#[derive(Clone, Debug)]
pub struct Inbound {
    generation: u32,
    mode: PointerMode,
    limits: InboundLimits,
    input_seq: u32,
    last_edge: u32,
    motion_applied: u32,
    applied: (i64, i64),
    /// Geometria vigente de quem recebe, no modo absoluto.
    geometry: u16,
    sync_seen: u32,
    future: [Option<Sample>; FUTURE_SLOTS],
}

impl Inbound {
    /// Começa uma geração.
    pub fn new(generation: u32, mode: PointerMode, limits: InboundLimits) -> Self {
        Self {
            generation,
            mode,
            limits,
            input_seq: 0,
            last_edge: 0,
            motion_applied: 0,
            applied: (0, 0),
            geometry: 0,
            sync_seen: 0,
            future: [None; FUTURE_SLOTS],
        }
    }

    /// Escolhe o modo do ponteiro. Só vale antes da primeira transição e do primeiro movimento.
    pub fn set_mode(&mut self, mode: PointerMode) {
        self.mode = mode;
    }

    /// Troca a geometria vigente. Posições da anterior deixam de valer imediatamente.
    pub fn set_geometry(&mut self, geometry: u16) {
        self.geometry = geometry;
    }

    /// Última transição aplicada.
    pub fn edge_applied(&self) -> u32 {
        self.last_edge
    }

    /// Última amostra de movimento aplicada ou absorvida.
    pub fn motion_applied(&self) -> u32 {
        self.motion_applied
    }

    /// Maior prova de progresso recebida.
    pub fn sync_seen(&self) -> u32 {
        self.sync_seen
    }

    /// Pacote da via confiável. Devolve em `sink` as ações correspondentes. Corpos sem efeito sobre
    /// a entrada só avançam a sequência e ficam a cargo de quem chama.
    pub fn input(&mut self, packet: &Packet, sink: &mut impl FnMut(Step)) -> Result<(), FlowError> {
        if packet.generation != self.generation {
            return Err(FlowError::Generation);
        }
        if packet.seq != self.input_seq.wrapping_add(1) {
            return Err(FlowError::Sequence);
        }
        let anchor = match packet.body {
            Body::Key { anchor, .. }
            | Body::Button { anchor, .. }
            | Body::Scroll { anchor, .. } => anchor,
            Body::Sync { counter } => {
                self.input_seq = packet.seq;
                self.sync_seen = self.sync_seen.max(counter);
                return Ok(());
            }
            Body::MotionRelative { .. } | Body::MotionAbsolute { .. } | Body::Pulse(_) => {
                return Err(FlowError::Mode);
            }
            _ => {
                self.input_seq = packet.seq;
                return Ok(());
            }
        };
        let point = match (self.mode, anchor) {
            (
                PointerMode::Relative,
                Anchor::Relative {
                    total_x, total_y, ..
                },
            ) => Point::Relative {
                x: total_x,
                y: total_y,
            },
            (
                PointerMode::Absolute,
                Anchor::Absolute {
                    geometry,
                    monitor,
                    x,
                    y,
                    ..
                },
            ) => Point::Absolute {
                geometry,
                monitor,
                x,
                y,
            },
            _ => return Err(FlowError::Mode),
        };
        self.input_seq = packet.seq;
        let on_target = self.go_to(point, sink);
        self.motion_applied = self.motion_applied.max(anchor.motion_seq());
        self.last_edge = packet.seq;
        if let Some(step) = edge_step(&packet.body, on_target) {
            sink(step);
        }
        self.release_future(sink);
        Ok(())
    }

    /// Pacote da via de movimento.
    pub fn motion(
        &mut self,
        now: Time,
        packet: &Packet,
        sink: &mut impl FnMut(Step),
    ) -> Result<(), FlowError> {
        if packet.generation != self.generation {
            return Err(FlowError::Generation);
        }
        let (edge, point) = match (self.mode, packet.body) {
            (
                PointerMode::Relative,
                Body::MotionRelative {
                    edge,
                    total_x,
                    total_y,
                },
            ) => (
                edge,
                Point::Relative {
                    x: total_x,
                    y: total_y,
                },
            ),
            (
                PointerMode::Absolute,
                Body::MotionAbsolute {
                    edge,
                    geometry,
                    monitor,
                    x,
                    y,
                },
            ) => (
                edge,
                Point::Absolute {
                    geometry,
                    monitor,
                    x,
                    y,
                },
            ),
            _ => return Err(FlowError::Mode),
        };
        let sample = Sample {
            edge,
            seq: packet.seq,
            point,
            since: now,
        };
        if edge > self.last_edge {
            self.hold(sample);
        } else {
            self.apply(sample, sink);
        }
        Ok(())
    }

    /// Cobra o prazo das transições citadas e ainda não recebidas.
    pub fn check(&self, now: Time) -> Result<(), FlowError> {
        let late = |s: &Sample| now >= s.since + self.limits.missing_edge;
        if self.future.iter().flatten().any(late) {
            Err(FlowError::MissingEdge)
        } else {
            Ok(())
        }
    }

    /// Aplica a amostra se ela ainda disser algo novo sobre a transição atual.
    fn apply(&mut self, sample: Sample, sink: &mut impl FnMut(Step)) {
        if sample.edge == self.last_edge && sample.seq > self.motion_applied {
            self.motion_applied = sample.seq;
            self.go_to(sample.point, sink);
        }
    }

    /// Leva o ponteiro ao ponto. Devolve falso se a posição não vale mais.
    fn go_to(&mut self, point: Point, sink: &mut impl FnMut(Step)) -> bool {
        match point {
            Point::Relative { x, y } => {
                let (dx, dy) = (x - self.applied.0, y - self.applied.1);
                if (dx, dy) != (0, 0) {
                    self.applied = (x, y);
                    sink(Step::MoveBy { dx, dy });
                }
                true
            }
            Point::Absolute {
                geometry,
                monitor,
                x,
                y,
            } => {
                let valid = geometry == self.geometry;
                if valid {
                    sink(Step::MoveTo { monitor, x, y });
                }
                valid
            }
        }
    }

    /// Guarda a amostra mais recente de cada transição futura. Sem espaço, fica com as transições
    /// mais próximas: as distantes serão cobertas pela própria âncora ou por amostras seguintes.
    fn hold(&mut self, sample: Sample) {
        if let Some(slot) = self
            .future
            .iter_mut()
            .flatten()
            .find(|s| s.edge == sample.edge)
        {
            if sample.seq > slot.seq {
                *slot = Sample {
                    since: slot.since,
                    ..sample
                };
            }
        } else if let Some(slot) = self.future.iter_mut().find(|s| s.is_none()) {
            *slot = Some(sample);
        } else if let Some(slot) = self.future.iter_mut().flatten().max_by_key(|s| s.edge)
            && sample.edge < slot.edge
        {
            *slot = sample;
        }
    }

    fn release_future(&mut self, sink: &mut impl FnMut(Step)) {
        for i in 0..FUTURE_SLOTS {
            if let Some(sample) = self.future[i].filter(|s| s.edge <= self.last_edge) {
                self.future[i] = None;
                self.apply(sample, sink);
            }
        }
    }
}

fn edge_step(body: &Body, on_target: bool) -> Option<Step> {
    match *body {
        Body::Key { key, phase, .. } => Some(Step::Key { key, phase }),
        Body::Button { button, phase, .. } => Some(Step::Button {
            button,
            phase,
            on_target,
        }),
        Body::Scroll { dx, dy, unit, .. } => Some(Step::Scroll {
            dx,
            dy,
            unit,
            on_target,
        }),
        _ => None,
    }
}
