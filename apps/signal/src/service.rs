//! Liga o núcleo ao relógio, ao provedor de relay e aos arquivos.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::SeqCst};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use kkvm_identity::{Moment, PeerId};
use kkvm_signal_api::{Problem, RELAY_LIFETIME, Refusal, Relay, RelayStatus, Servers};
use tokio::sync::Notify;
use tokio::time::{Instant, timeout_at};

use crate::counters::{Count, Counters};
use crate::files::{FileError, Folder};
use crate::hub::{Admission, Hub, RelayRules, RelayStep, SessionId, Usage};
use crate::relay::{RelayFailure, RelayProvider};

/// Quanto um pedido de relay espera pelo provedor antes de responder sem credencial.
const RELAY_WAIT: Duration = Duration::from_secs(8);
/// Leituras seguidas do registro que podem falhar antes de ninguém mais ser admitido.
const REGISTRY_PATIENCE: u8 = 3;

/// Provedor de relay e seus tetos.
pub struct RelaySetup {
    /// Quem emite.
    pub provider: Arc<dyn RelayProvider>,
    /// Credenciais por mês, somando todos.
    pub per_month: u32,
    /// Credenciais por dia, para cada instalação.
    pub per_day: u32,
}

/// Configuração do sinalizador.
pub struct Settings {
    /// Endereço que as instalações usam, como `https://kvm.example.com`.
    pub origin: String,
    /// Onde ficam o registro e o uso do relay.
    pub folder: Folder,
    /// Servidores STUN informados a quem negocia.
    pub stun: Vec<String>,
    /// Relay, se houver.
    pub relay: Option<RelaySetup>,
}

/// Sinalizador em funcionamento.
pub struct Service {
    hub: Mutex<Hub>,
    /// Avisa quem espera de que algo mudou. São poucas instalações: todas acordam e olham de novo.
    changed: Notify,
    folder: Folder,
    stun: Vec<String>,
    provider: Option<Arc<dyn RelayProvider>>,
    /// Marca deste funcionamento, diferente a cada início.
    pub instance: [u8; 16],
    /// Contagens.
    pub counters: Counters,
    started: Instant,
    registry_failures: AtomicU8,
    closing: AtomicBool,
}

impl Service {
    /// Prepara o sinalizador com o registro atual. Nenhuma sessão anterior é recuperada.
    pub fn new(settings: Settings) -> Result<Arc<Self>, FileError> {
        let (provider, per_month, per_day) = match settings.relay {
            Some(relay) => (Some(relay.provider), relay.per_month, relay.per_day),
            None => (None, 0, 0),
        };
        let rules = RelayRules {
            configured: provider.is_some(),
            per_month,
            per_day,
        };
        let admission = settings.folder.registry()?.admission();
        let usage = settings.folder.usage()?;
        Ok(Arc::new(Self {
            hub: Mutex::new(Hub::new(&settings.origin, admission, rules, usage)),
            changed: Notify::new(),
            folder: settings.folder,
            stun: settings.stun,
            provider,
            instance: kkvm_identity::random(),
            counters: Counters::default(),
            started: Instant::now(),
            registry_failures: AtomicU8::new(0),
            closing: AtomicBool::new(false),
        }))
    }

    /// Instante atual nos dois relógios.
    pub fn now(&self) -> Moment {
        let unix = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
        Moment {
            mono: self.started.elapsed(),
            unix: unix.map_or(0, |d| d.as_secs()),
        }
    }

    /// Usa o núcleo. A trava nunca atravessa uma espera.
    pub fn hub<T>(&self, step: impl FnOnce(&mut Hub, Moment) -> T) -> T {
        let now = self.now();
        step(
            &mut self.hub.lock().unwrap_or_else(PoisonError::into_inner),
            now,
        )
    }

    /// Acorda quem espera por mudança.
    pub fn wake(&self) {
        self.changed.notify_waiters();
    }

    /// Repete `step` a cada mudança, até ele responder ou o prazo acabar.
    pub async fn wait_for<T>(
        &self,
        limit: Duration,
        mut step: impl FnMut(&mut Hub, Moment) -> Option<Result<T, Problem>>,
    ) -> Result<Option<T>, Problem> {
        let deadline = Instant::now() + limit;
        loop {
            // Inscreve-se antes de olhar, para não perder uma mudança que chegue entre as duas coisas.
            let mut changed = std::pin::pin!(self.changed.notified());
            changed.as_mut().enable();
            if self.closing.load(SeqCst) {
                return Err(Refusal::ShuttingDown.into());
            }
            if let Some(answer) = self.hub(&mut step) {
                return answer.map(Some);
            }
            if timeout_at(deadline, changed).await.is_err() {
                return Ok(None);
            }
        }
    }

    /// Servidores de conexão para `me`. Só a falta de sessão é erro: sem relay, sobra a rota direta.
    pub async fn servers(
        self: &Arc<Self>,
        me: PeerId,
        session: SessionId,
    ) -> Result<Servers, Problem> {
        let step = self.wait_for(RELAY_WAIT, |hub, now| match hub.relay(&me, &session, now) {
            Ok(RelayStep::Wait) => None,
            Ok(RelayStep::Issue(usage)) => {
                self.issue(me, session, usage);
                None
            }
            Ok(RelayStep::Answer(status, relay)) => Some(Ok((status, relay))),
            Err(problem) => Some(Err(problem)),
        });
        let (relay_status, relay): (RelayStatus, Option<Relay>) =
            step.await?.unwrap_or((RelayStatus::Unavailable, None));
        Ok(Servers {
            stun: self.stun.clone(),
            relay,
            relay_status,
        })
    }

    /// Pede a credencial em uma tarefa própria: se quem pediu desistir, o resultado ainda é guardado
    /// ou revogado.
    fn issue(self: &Arc<Self>, me: PeerId, session: SessionId, usage: Usage) {
        let service = self.clone();
        tokio::spawn(async move {
            // A trava do arquivo e a sincronização do disco não bloqueiam o atendimento.
            // Sem gravar o uso antes, a cota não valeria depois de um reinício.
            let folder = service.folder.clone();
            let saved = tokio::task::spawn_blocking(move || folder.set_usage(usage)).await;
            let result = match (&service.provider, saved) {
                (Some(provider), Ok(Ok(()))) => provider.issue(RELAY_LIFETIME).await,
                _ => Err(RelayFailure::Unavailable),
            };
            service.counters.add(match result {
                Ok(_) => Count::RelayIssued,
                Err(_) => Count::RelayFailed,
            });
            if result == Err(RelayFailure::Key) {
                service.counters.add(Count::RelayKeyRefused);
            }
            service.hub(|hub, now| hub.relay_issued(&me, &session, result.ok(), now));
            service.wake();
            service.revoke_unused().await;
        });
    }

    /// Relê o registro e descarta o que venceu. Chamado de tempos em tempos.
    pub fn tick(self: &Arc<Self>) {
        let admission = match self.folder.registry() {
            Ok(registry) => {
                self.registry_failures.store(0, SeqCst);
                Some(registry.admission())
            }
            // Uma leitura pode coincidir com a troca do arquivo. Se continuar falhando, ninguém mais
            // é admitido: não dá para saber quem foi retirado.
            Err(_) => {
                let failures = self.registry_failures.load(SeqCst).saturating_add(1);
                self.registry_failures.store(failures, SeqCst);
                (failures >= REGISTRY_PATIENCE).then(Admission::default)
            }
        };
        let changed = self.hub(|hub, now| {
            hub.expire(now);
            admission.is_some_and(|admission| hub.set_admission(admission))
        });
        if changed {
            self.wake();
        }
        // Em outra tarefa: um provedor lento não pode atrasar a próxima leitura do registro.
        let service = self.clone();
        tokio::spawn(async move { service.revoke_unused().await });
    }

    /// Invalida no provedor as credenciais de sessões que acabaram. É melhor esforço: elas vencem
    /// sozinhas.
    async fn revoke_unused(&self) {
        let Some(provider) = &self.provider else {
            return;
        };
        for username in self.hub(|hub, _| hub.take_revocations()) {
            if provider.revoke(&username).await.is_ok() {
                self.counters.add(Count::RelayRevoked);
            }
        }
    }

    /// Encerra tudo: as esperas terminam, ninguém mais é admitido e as credenciais de relay são
    /// revogadas.
    pub async fn close(&self) {
        self.closing.store(true, SeqCst);
        self.hub(|hub, _| hub.set_admission(Admission::default()));
        self.wake();
        self.revoke_unused().await;
    }

    /// Uso do relay neste mês e o teto.
    pub fn relay_usage(&self) -> (u32, u32) {
        self.hub(|hub, now| hub.relay_usage(now))
    }

    /// Linha do registro, só com números.
    pub fn summary(&self) -> String {
        let (members, sessions, ended) = self.hub(|hub, _| hub.totals());
        let (issued, limit) = self.relay_usage();
        format!(
            "presentes={members} sessoes={sessions} sessoes_encerradas={ended} \
             relay_no_mes={issued}/{limit} {}",
            self.counters.line()
        )
    }
}
