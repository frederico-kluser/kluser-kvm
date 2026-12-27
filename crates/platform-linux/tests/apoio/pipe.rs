//! Liga a captura de um computador à aplicação no outro, sem rede no meio.

use std::time::{Duration, Instant};

use kkvm_guard::{Captured, GateReader, Totals};
use kkvm_input_flow::{Edge, Outbound, SendPolicy};
use kkvm_platform::Injector;
use kkvm_receiver::{Limits, Receiver};
use kkvm_wire::{Packet, PointerMode};

use super::Boxed;

pub struct Pipe {
    pub receiver: Receiver<Boxed>,
    reader: GateReader,
    outbound: Outbound,
    start: Instant,
    last: Totals,
}

impl Pipe {
    pub fn new(reader: GateReader, injector: Box<dyn Injector>) -> Self {
        let mode = PointerMode::Relative;
        Self {
            receiver: Receiver::open(1, mode, Boxed(injector), Limits::default(), Duration::ZERO),
            reader,
            outbound: Outbound::new(1, mode, SendPolicy::default()),
            start: Instant::now(),
            last: Totals::default(),
        }
    }

    fn deliver(&mut self, packet: Packet) {
        let bytes = packet.encode().unwrap();
        let now = self.start.elapsed();
        self.receiver.alive(now, Duration::ZERO);
        self.receiver
            .packet(now, packet.body.lane(), bytes.as_slice())
            .unwrap();
    }

    /// Leva o que foi capturado até agora.
    pub fn pump(&mut self) {
        let mut captured = Vec::new();
        self.reader.drain(&mut |c| captured.push(c));
        for item in captured {
            let (at, edge) = match item {
                Captured::Engaged => continue,
                Captured::Motion(at) => (at, None),
                Captured::Key { key, phase, at } => (at, Some(Edge::Key { key, phase })),
                Captured::Button { button, phase, at } => {
                    (at, Some(Edge::Button { button, phase }))
                }
                Captured::Scroll { dx, dy, unit, at } => (at, Some(Edge::Scroll { dx, dy, unit })),
            };
            let (dx, dy) = at.since(self.last);
            self.last = at;
            self.outbound.move_by(dx, dy);
            if let Some(edge) = edge {
                let packet = self.outbound.edge(edge);
                self.deliver(packet);
            }
        }
        if let Some(packet) = self.outbound.poll_motion(self.start.elapsed()) {
            self.deliver(packet);
        }
    }
}
