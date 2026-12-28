use std::time::Duration;

use kkvm_wire::{Anchor, Body, KeyUsage, MAX_TOTAL, Packet, Phase, PointerMode, ScrollUnit};

use crate::Time;
use crate::cadence::Cadence;

/// Cadência de envio de movimento.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SendPolicy {
    /// Intervalo mínimo entre amostras, por melhor que seja a rede. Movimento mais rápido é agregado.
    pub min_interval: Duration,
    /// Primeira espera antes de repetir a última amostra não confirmada.
    pub resend_after: Duration,
    /// Teto da espera, que dobra a cada repetição.
    pub resend_cap: Duration,
}

impl SendPolicy {
    /// Política para uma taxa máxima de amostras por segundo.
    pub fn at_rate(per_second: u32) -> Self {
        Self {
            min_interval: Duration::from_secs(1) / per_second.max(1),
            resend_after: Duration::from_millis(15),
            resend_cap: Duration::from_millis(100),
        }
    }
}

impl Default for SendPolicy {
    fn default() -> Self {
        Self::at_rate(1_000)
    }
}

/// Transição a enviar, ainda sem âncora.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// Tecla.
    Key { key: KeyUsage, phase: Phase },
    /// Botão.
    Button { button: u8, phase: Phase },
    /// Rolagem.
    Scroll { dx: i32, dy: i32, unit: ScrollUnit },
}

/// Posição corrente do ponteiro de quem controla.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Position {
    /// Totais acumulados em 1/256 de pixel.
    Relative { total_x: i64, total_y: i64 },
    /// Ponto normalizado sobre um monitor remoto.
    Absolute {
        geometry: u16,
        monitor: u8,
        x: u32,
        y: u32,
    },
}

impl Position {
    fn start(mode: PointerMode) -> Self {
        match mode {
            PointerMode::Relative => Self::Relative {
                total_x: 0,
                total_y: 0,
            },
            PointerMode::Absolute => Self::Absolute {
                geometry: 0,
                monitor: 0,
                x: 0,
                y: 0,
            },
        }
    }
}

/// Lado que envia: numera transições, agrega movimento e repete a última amostra até confirmar.
#[derive(Clone, Debug)]
pub struct Outbound {
    generation: u32,
    policy: SendPolicy,
    cadence: Cadence,
    position: Position,
    /// Há movimento que nenhuma amostra ou âncora representou ainda.
    dirty: bool,
    input_seq: u32,
    motion_seq: u32,
    last_edge: u32,
    sync: u32,
    last_sent_at: Option<Time>,
    /// Última amostra, enquanto não for confirmada nem absorvida por uma âncora.
    unconfirmed: Option<Unconfirmed>,
}

#[derive(Clone, Copy, Debug)]
struct Unconfirmed {
    packet: Packet,
    next_at: Time,
    wait: Duration,
}

impl Outbound {
    /// Começa uma geração com tudo neutro.
    pub fn new(generation: u32, mode: PointerMode, policy: SendPolicy) -> Self {
        Self {
            generation,
            policy,
            cadence: Cadence::default(),
            position: Position::start(mode),
            dirty: false,
            input_seq: 0,
            motion_seq: 0,
            last_edge: 0,
            sync: 0,
            last_sent_at: None,
            unconfirmed: None,
        }
    }

    /// Escolhe o modo do ponteiro. Só vale antes da primeira transição e do primeiro movimento.
    pub fn set_mode(&mut self, mode: PointerMode) {
        self.position = Position::start(mode);
    }

    /// Soma um deslocamento em 1/256 de pixel. Sem efeito no modo absoluto.
    pub fn move_by(&mut self, dx: i64, dy: i64) {
        if let Position::Relative { total_x, total_y } = &mut self.position
            && (dx, dy) != (0, 0)
        {
            *total_x = total_x.saturating_add(dx).clamp(-MAX_TOTAL, MAX_TOTAL);
            *total_y = total_y.saturating_add(dy).clamp(-MAX_TOTAL, MAX_TOTAL);
            self.dirty = true;
        }
    }

    /// Define o ponto normalizado. Sem efeito no modo relativo.
    pub fn move_to(&mut self, geometry: u16, monitor: u8, x: u32, y: u32) {
        let next = Position::Absolute {
            geometry,
            monitor,
            x,
            y,
        };
        if matches!(self.position, Position::Absolute { .. }) && self.position != next {
            self.position = next;
            self.dirty = true;
        }
    }

    /// Transição com a âncora do instante atual. A âncora absorve o movimento pendente.
    pub fn edge(&mut self, edge: Edge) -> Packet {
        if std::mem::take(&mut self.dirty) {
            self.motion_seq = self.motion_seq.wrapping_add(1);
        }
        self.unconfirmed = None;
        let motion_seq = self.motion_seq;
        let anchor = match self.position {
            Position::Relative { total_x, total_y } => Anchor::Relative {
                motion_seq,
                total_x,
                total_y,
            },
            Position::Absolute {
                geometry,
                monitor,
                x,
                y,
            } => Anchor::Absolute {
                motion_seq,
                geometry,
                monitor,
                x,
                y,
            },
        };
        let packet = self.reliable(match edge {
            Edge::Key { key, phase } => Body::Key { anchor, key, phase },
            Edge::Button { button, phase } => Body::Button {
                anchor,
                button,
                phase,
            },
            Edge::Scroll { dx, dy, unit } => Body::Scroll {
                anchor,
                dx,
                dy,
                unit,
            },
        });
        self.last_edge = packet.seq;
        packet
    }

    /// Qualquer outro corpo da via confiável, na mesma sequência contínua.
    pub fn reliable(&mut self, body: Body) -> Packet {
        self.input_seq = self.input_seq.wrapping_add(1);
        Packet {
            generation: self.generation,
            seq: self.input_seq,
            body,
        }
    }

    /// Prova de progresso da via confiável.
    pub fn sync(&mut self) -> Packet {
        self.sync = self.sync.wrapping_add(1);
        self.reliable(Body::Sync { counter: self.sync })
    }

    /// Último contador de progresso enviado.
    pub fn last_sync(&self) -> u32 {
        self.sync
    }

    /// Ida e volta medida agora. Em uma rede lenta ou com fila, o movimento passa a sair em menos amostras.
    pub fn pace(&mut self, now: Time, rtt: Duration) {
        self.cadence.measured(now, rtt);
    }

    /// Quando a próxima amostra nova pode sair.
    fn next_sample_at(&self) -> Time {
        let interval = self.policy.min_interval.max(self.cadence.interval());
        self.last_sent_at.map_or(Time::ZERO, |at| at + interval)
    }

    /// Amostra de movimento devida agora, se houver: nova, ou repetição da última não confirmada.
    pub fn poll_motion(&mut self, now: Time) -> Option<Packet> {
        if self.dirty {
            if now < self.next_sample_at() {
                return None;
            }
            self.dirty = false;
            self.motion_seq = self.motion_seq.wrapping_add(1);
            let edge = self.last_edge;
            let body = match self.position {
                Position::Relative { total_x, total_y } => Body::MotionRelative {
                    edge,
                    total_x,
                    total_y,
                },
                Position::Absolute {
                    geometry,
                    monitor,
                    x,
                    y,
                } => Body::MotionAbsolute {
                    edge,
                    geometry,
                    monitor,
                    x,
                    y,
                },
            };
            let packet = Packet {
                generation: self.generation,
                seq: self.motion_seq,
                body,
            };
            self.last_sent_at = Some(now);
            let wait = self.policy.resend_after;
            self.unconfirmed = Some(Unconfirmed {
                packet,
                next_at: now + wait,
                wait,
            });
            return Some(packet);
        }
        let pending = self.unconfirmed.as_mut()?;
        if now < pending.next_at {
            return None;
        }
        pending.wait = (pending.wait * 2).min(self.policy.resend_cap);
        pending.next_at = now + pending.wait;
        Some(pending.packet)
    }

    /// Quando [`Outbound::poll_motion`] terá algo a dizer.
    pub fn next_motion_at(&self) -> Option<Time> {
        if self.dirty {
            return Some(self.next_sample_at());
        }
        self.unconfirmed.map(|p| p.next_at)
    }

    /// Confirmação vinda no pulso do par.
    pub fn confirm_motion(&mut self, applied: u32) {
        if self.unconfirmed.is_some_and(|p| applied >= p.packet.seq) {
            self.unconfirmed = None;
        }
    }
}
