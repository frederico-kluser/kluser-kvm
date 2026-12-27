use std::time::Duration;

use kkvm_wire::Pulse;

use crate::Time;

/// Cadência e prazo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HealthConfig {
    /// Intervalo entre pulsos e entre provas da via confiável.
    pub period: Duration,
    /// Tempo sem progresso até encerrar.
    pub limit: Duration,
}

impl Default for HealthConfig {
    fn default() -> Self {
        Self {
            period: Duration::from_millis(100),
            limit: Duration::from_millis(500),
        }
    }
}

/// Qual garantia deixou de progredir.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stall {
    /// Os desafios deste lado não voltam: um dos sentidos parou.
    Echo,
    /// O par não confirma mais a via confiável que sai daqui.
    ReliableOut,
    /// A via confiável que chega aqui parou.
    ReliableIn,
}

/// Progresso informado pelo par.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PeerProgress {
    /// Última transição aplicada.
    pub edge: u32,
    /// Última amostra de movimento aplicada.
    pub motion: u32,
}

/// Desafios em voo. Com um pulso a cada 100 ms, cobre bem mais que o prazo.
const IN_FLIGHT: usize = 16;

/// Prova, dos dois lados, que os dois sentidos e a via confiável continuam andando.
///
/// Um pulso só conta quando devolve um desafio **mais novo** que o último devolvido e emitido há
/// menos tempo que o prazo. Assim, pulsos atrasados, repetidos ou vindos de um par que já não nos
/// ouve não renovam nada.
#[derive(Clone, Debug)]
pub struct Health {
    config: HealthConfig,
    next_nonce: u64,
    sent: [(u64, Time); IN_FLIGHT],
    next_pulse: Time,
    next_sync: Time,
    peer_nonce: Option<(u64, Time)>,
    last_echo: u64,
    echo_at: Time,
    sync_out: (u32, Time),
    sync_in: (u32, Time),
    rtt: Option<Duration>,
}

impl Health {
    /// Começa a contar agora. `seed` só precisa diferir entre sessões; a autenticidade vem do canal.
    pub fn new(config: HealthConfig, seed: u64, now: Time) -> Self {
        Self {
            config,
            // Longe de zero e do estouro.
            next_nonce: (seed >> 2) + 1,
            sent: [(0, Time::ZERO); IN_FLIGHT],
            next_pulse: now,
            next_sync: now,
            peer_nonce: None,
            last_echo: 0,
            echo_at: now,
            sync_out: (0, now),
            sync_in: (0, now),
            rtt: None,
        }
    }

    /// Volta a contar os prazos daqui, sem esquecer os desafios enviados. Use quando o par aparece.
    pub fn restart(&mut self, now: Time) {
        self.echo_at = now;
        self.sync_out.1 = now;
        self.sync_in.1 = now;
    }

    /// Pulso devido agora. `applied` é o progresso local a informar.
    pub fn pulse(&mut self, now: Time, applied: PeerProgress) -> Option<Pulse> {
        if now < self.next_pulse {
            return None;
        }
        self.next_pulse = now + self.config.period;
        let nonce = self.next_nonce;
        self.next_nonce += 1;
        self.sent[(nonce % IN_FLIGHT as u64) as usize] = (nonce, now);
        let (echo, delay) = self
            .peer_nonce
            .map_or((0, Duration::ZERO), |(n, at)| (n, now.saturating_sub(at)));
        Some(Pulse {
            nonce,
            echo,
            echo_delay_us: u32::try_from(delay.as_micros()).unwrap_or(u32::MAX),
            sync_seen: self.sync_in.0,
            edge_applied: applied.edge,
            motion_applied: applied.motion,
        })
    }

    /// Se é hora de enviar uma prova pela via confiável.
    pub fn sync_due(&mut self, now: Time) -> bool {
        let due = now >= self.next_sync;
        if due {
            self.next_sync = now + self.config.period;
        }
        due
    }

    /// Pulso recebido. Devolve o progresso do par, ou `None` se o pulso é mais velho que um já
    /// recebido.
    pub fn on_pulse(&mut self, now: Time, pulse: &Pulse) -> Option<PeerProgress> {
        if self.peer_nonce.is_some_and(|(last, _)| pulse.nonce <= last) {
            return None;
        }
        self.peer_nonce = Some((pulse.nonce, now));
        let (nonce, sent_at) = self.sent[(pulse.echo % IN_FLIGHT as u64) as usize];
        let age = now.saturating_sub(sent_at);
        if pulse.echo > self.last_echo && nonce == pulse.echo && age <= self.config.limit {
            self.last_echo = pulse.echo;
            self.echo_at = now;
            self.rtt = Some(age.saturating_sub(Duration::from_micros(pulse.echo_delay_us.into())));
        }
        if pulse.sync_seen > self.sync_out.0 {
            self.sync_out = (pulse.sync_seen, now);
        }
        Some(PeerProgress {
            edge: pulse.edge_applied,
            motion: pulse.motion_applied,
        })
    }

    /// Prova recebida pela via confiável.
    pub fn on_sync(&mut self, now: Time, counter: u32) {
        if counter > self.sync_in.0 {
            self.sync_in = (counter, now);
        }
    }

    /// Instante do progresso mais atrasado entre as três garantias.
    pub fn progress_at(&self) -> Time {
        self.echo_at.min(self.sync_out.1).min(self.sync_in.1)
    }

    /// Garantia vencida, se houver.
    pub fn stalled(&self, now: Time) -> Option<Stall> {
        let late = |at: Time| now >= at + self.config.limit;
        if late(self.echo_at) {
            Some(Stall::Echo)
        } else if late(self.sync_out.1) {
            Some(Stall::ReliableOut)
        } else if late(self.sync_in.1) {
            Some(Stall::ReliableIn)
        } else {
            None
        }
    }

    /// Próximo instante em que há algo a enviar.
    pub fn next_send(&self) -> Time {
        self.next_pulse.min(self.next_sync)
    }

    /// Próximo instante em que há algo a enviar ou a cobrar.
    pub fn next_deadline(&self) -> Time {
        self.next_send()
            .min(self.progress_at() + self.config.limit)
    }

    /// Última ida e volta medida, descontado o tempo de espera do par.
    pub fn rtt(&self) -> Option<Duration> {
        self.rtt
    }
}
