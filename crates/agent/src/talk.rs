use std::time::Duration;

use kkvm_input_flow::{Edge, Outbound, SendPolicy};
use kkvm_ipc::{Bytes, Event};
use kkvm_receiver::{Health, HealthConfig, PeerProgress, Time};
use kkvm_wire::{Body, Lane, Packet, PointerMode, Pulse, StopReason, WireError};

use crate::line::Outbox;

/// Até quando esperar a primeira palavra do processo do par. O tempo conta desde a abertura.
const ARRIVAL: Duration = Duration::from_secs(10);

/// Conversa com o processo do par, igual nos dois papéis: numeração da via confiável, pulsos e provas de
/// progresso.
pub(crate) struct Talk {
    generation: u32,
    flow: Outbound,
    health: Health,
    /// O par já falou. Antes disso, só se cobra a chegada dele.
    met: bool,
    pulses: u32,
    sampling: [Intervals; 5],
}

impl Talk {
    pub fn new(generation: u32, seed: u64) -> Self {
        Self {
            generation,
            flow: Outbound::new(generation, PointerMode::Relative, SendPolicy::default()),
            health: Health::new(HealthConfig::default(), seed, Time::ZERO),
            met: false,
            pulses: 0,
            sampling: Default::default(),
        }
    }

    /// Movimento e âncoras de quem controla.
    pub fn flow(&mut self) -> &mut Outbound {
        &mut self.flow
    }

    /// Quando há movimento a enviar ou a repetir.
    pub fn next_motion_at(&self) -> Time {
        self.flow.next_motion_at().unwrap_or(Time::MAX)
    }

    /// Corpo de controle, na ordem da via confiável.
    pub fn say(&mut self, body: Body, out: &Outbox) {
        send(self.flow.reliable(body), out);
    }

    /// Transição, com a âncora de agora.
    pub fn edge(&mut self, edge: Edge, out: &Outbox) {
        send(self.flow.edge(edge), out);
    }

    /// Amostra de movimento, se houver uma devida. Devolve se enviou.
    pub fn motion(&mut self, now: Time, out: &Outbox) -> bool {
        let packet = self.flow.poll_motion(now);
        if let Some(packet) = packet {
            send(packet, out);
        }
        packet.is_some()
    }

    /// Pacote vindo do par, já conferido quanto a versão, via e geração. `None` para uma extensão que esta
    /// versão não conhece e pode ignorar.
    pub fn open(&self, lane: Lane, bytes: &[u8]) -> Result<Option<Packet>, StopReason> {
        let packet = match Packet::decode(bytes) {
            Ok(packet) => packet,
            Err(e) if e.is_ignorable() => return Ok(None),
            Err(WireError::Version(_)) => return Err(StopReason::Incompatible),
            Err(_) => return Err(StopReason::Protocol),
        };
        if packet.generation != self.generation || packet.body.lane() != lane {
            return Err(StopReason::Protocol);
        }
        Ok(Some(packet))
    }

    pub fn hear_pulse(&mut self, now: Time, pulse: &Pulse) {
        self.meet(now);
        self.sampling[2].record(now);
        if let Some(progress) = self.health.on_pulse(now, pulse) {
            self.flow.confirm_motion(progress.motion);
            if let Some(rtt) = self.health.rtt() {
                self.flow.pace(now, rtt);
            }
        }
    }

    pub fn hear_sync(&mut self, now: Time, counter: u32) {
        self.meet(now);
        self.sampling[3].record(now);
        self.health.on_sync(now, counter);
    }

    fn meet(&mut self, now: Time) {
        if !self.met {
            self.met = true;
            self.health.restart(now);
        }
    }

    /// Há quanto tempo a comunicação não progride.
    pub fn age(&self, now: Time) -> Duration {
        now.saturating_sub(self.health.progress_at())
    }

    pub fn rtt(&self) -> Option<Duration> {
        self.health.rtt()
    }

    /// Envia o que for devido e cobra o par.
    pub fn tick(
        &mut self,
        now: Time,
        applied: PeerProgress,
        out: &Outbox,
    ) -> Result<(), StopReason> {
        self.sampling[0].record(now);
        let late = if self.met {
            self.health.stalled(now).is_some()
        } else {
            now >= ARRIVAL
        };
        if late {
            if std::env::var_os("KKVM_PROVA_PULSOS").is_some() {
                let silence = self
                    .sampling
                    .each_ref()
                    .map(|h| now.saturating_sub(h.last).as_millis() / 100);
                eprintln!(
                    "Prazos no agente {:?}, contagens por faixa até 120, 150, 200, 300, 400, 500 e acima. Ordem laço, emissão, pulso recebido, prova recebida, progresso. Períodos inteiros de 100 ms sem notícia {silence:?}, totais {:?}",
                    self.health.stalled(now),
                    self.sampling.each_ref().map(|h| h.counts)
                );
            }
            return Err(StopReason::Timeout);
        }
        if let Some(pulse) = self.health.pulse(now, applied) {
            self.sampling[1].record(now);
            self.pulses = self.pulses.wrapping_add(1);
            let packet = Packet {
                generation: self.generation,
                seq: self.pulses,
                body: Body::Pulse(pulse),
            };
            send(packet, out);
            let rtt = self.rtt().unwrap_or_default().as_micros();
            out.send(Event::Alive(
                self.pulses,
                u32::try_from(rtt).unwrap_or(u32::MAX),
            ));
        }
        self.sampling[4].record(self.health.progress_at());
        if self.health.sync_due(now) {
            send(self.flow.sync(), out);
        }
        Ok(())
    }

    /// Próximo instante em que [`Talk::tick`] tem algo a fazer.
    pub fn deadline(&self) -> Time {
        if self.met {
            self.health.next_deadline()
        } else {
            self.health.next_send().min(ARRIVAL)
        }
    }
}

fn send(packet: Packet, out: &Outbox) {
    match packet.encode() {
        Ok(bytes) => out.send(Event::Packet(packet.body.lane(), Bytes(bytes.to_vec()))),
        // Quem monta o corpo já respeita os limites. Se algo escapar, o buraco na sequência encerra a sessão
        // no par, que é o lado seguro do erro.
        Err(_) => debug_assert!(false, "corpo fora do contrato"),
    }
}

// Sonda temporária do ensaio de repouso. Só contagens, sem dados do evento.
#[derive(Default)]
struct Intervals {
    counts: [u32; 7],
    last: Time,
}
impl Intervals {
    fn record(&mut self, now: Time) {
        if now == self.last {
            return;
        }
        let gap = now.saturating_sub(self.last).as_millis();
        let slot = [120, 150, 200, 300, 400, 500].partition_point(|&t| t < gap);
        self.counts[slot] += 1;
        self.last = now;
    }
}
