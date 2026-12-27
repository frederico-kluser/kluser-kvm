use std::time::Duration;

/// Quem precisa demonstrar progresso.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    /// Laço da interface.
    Interface,
    /// Laço de rede.
    Network,
    /// Processo que opera a entrada.
    Agent,
}

const SOURCES: usize = 3;

/// Cobra progresso, e não apenas presença: um contador que chega repetido não renova o prazo, então
/// uma thread viva não mascara outra travada.
#[derive(Clone, Debug)]
pub struct Supervisor {
    limit: Duration,
    seen: [Option<(u32, Duration)>; SOURCES],
}

impl Supervisor {
    /// Prazo padrão sem progresso.
    pub const LIMIT: Duration = Duration::from_millis(500);

    /// Supervisiona com o prazo dado.
    pub fn new(limit: Duration) -> Self {
        Self {
            limit,
            seen: [None; SOURCES],
        }
    }

    /// Começa a cobrar uma fonte a partir de agora.
    pub fn watch(&mut self, source: Source, now: Duration) {
        self.seen[source as usize] = Some((0, now));
    }

    /// Deixa de cobrar uma fonte.
    pub fn unwatch(&mut self, source: Source) {
        self.seen[source as usize] = None;
    }

    /// Registra o contador de progresso de uma fonte cobrada.
    pub fn progress(&mut self, source: Source, counter: u32, now: Duration) {
        if let Some((last, at)) = &mut self.seen[source as usize]
            && *last != counter
        {
            *last = counter;
            *at = now;
        }
    }

    /// Primeira fonte parada além do prazo.
    pub fn stalled(&self, now: Duration) -> Option<Source> {
        [Source::Interface, Source::Network, Source::Agent]
            .into_iter()
            .find(|s| {
                self.seen[*s as usize].is_some_and(|(_, at)| now.saturating_sub(at) >= self.limit)
            })
    }
}

impl Default for Supervisor {
    fn default() -> Self {
        Self::new(Self::LIMIT)
    }
}
