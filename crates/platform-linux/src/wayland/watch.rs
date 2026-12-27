//! Parada física de quem recebe, pelo portal GlobalShortcuts.
//!
//! O Wayland não deixa observar o teclado. O que existe é um atalho global que a pessoa aceita, e
//! pode trocar, em um diálogo do sistema. Por isso só a parada chega aqui, sempre como a mesma
//! tecla, seja qual for o atalho escolhido. O que a pessoa digita não é percebido.

use std::convert::Infallible;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use ashpd::desktop::Session;
use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut, Shortcut, ShortcutsChanged};
use kkvm_platform::{DeviceError, KeyUsage, LocalSink, LocalWatch, Phase};

use super::portal::{GLOBAL_SHORTCUTS, Portal, refused};
use crate::detect::Environment;
use crate::session;
use crate::worker::{Quit, Worker};

/// Tecla de parada padrão, sugerida ao sistema e informada a quem observa: F8.
const STOP: KeyUsage = KeyUsage::keyboard(0x41);
const TRIGGER: &str = "F8";

/// Quanto a pessoa tem para responder. Quem chama não tem como desistir antes.
const CONSENT_LIMIT: Duration = Duration::from_secs(120);

pub(crate) struct PortalWatch {
    listener: Arc<Mutex<Listener>>,
    _worker: Worker,
}

/// Quem ouve o atalho.
#[derive(Default)]
enum Listener {
    #[default]
    Nobody,
    Sink(Arc<dyn LocalSink>),
    /// O atalho não existe mais.
    Over,
}

impl PortalWatch {
    /// Registra o atalho, o que pode abrir um diálogo do sistema.
    pub(crate) fn open(environment: &Environment) -> Result<Self, DeviceError> {
        let listener = Arc::new(Mutex::new(Listener::Nobody));
        let (ready, answer) = mpsc::channel();
        let worker = {
            let (environment, listener) = (environment.clone(), Arc::clone(&listener));
            Worker::spawn("kkvm-wayland-parada", move |quit| async move {
                run(&environment, &listener, ready, quit).await;
            })?
        };
        match answer.recv_timeout(CONSENT_LIMIT) {
            Ok(Ok(())) => Ok(Self {
                listener,
                _worker: worker,
            }),
            Ok(Err(error)) => Err(error),
            Err(RecvTimeoutError::Timeout) => Err(DeviceError::Declined),
            Err(RecvTimeoutError::Disconnected) => Err(DeviceError::Lost),
        }
    }
}

impl LocalWatch for PortalWatch {
    fn start(&mut self, sink: Arc<dyn LocalSink>) -> Result<(), DeviceError> {
        let mut listener = lock(&self.listener);
        if matches!(*listener, Listener::Over) {
            return Err(DeviceError::Lost);
        }
        *listener = Listener::Sink(sink);
        Ok(())
    }

    fn stop(&mut self) {
        let mut listener = lock(&self.listener);
        if matches!(*listener, Listener::Sink(_)) {
            *listener = Listener::Nobody;
        }
    }
}

fn lock(listener: &Mutex<Listener>) -> MutexGuard<'_, Listener> {
    listener.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Mantém o atalho até algo encerrar.
async fn run(
    environment: &Environment,
    listener: &Mutex<Listener>,
    ready: Sender<Result<(), DeviceError>>,
    mut quit: Quit,
) {
    let mut bound = None;
    let end = tokio::select! {
        biased;
        () = quit.asked() => DeviceError::Lost,
        () = session::away(environment.system_bus.as_deref()) => DeviceError::SessionChanged,
        end = async {
            let bound = bound.insert(Bound::ask(environment).await?);
            let _ = ready.send(Ok(()));
            bound.follow(listener).await
        } => match end {
            Err(error) => error,
        },
    };
    // Só chega a alguém se o atalho ainda não tinha sido entregue.
    let _ = ready.send(Err(end));
    if let Listener::Sink(sink) = std::mem::replace(&mut *lock(listener), Listener::Over) {
        sink.session_changed();
    }
    if let Some(bound) = bound {
        bound.portal.close(&bound.session).await;
    }
}

struct Bound {
    portal: Portal,
    session: Session<GlobalShortcuts>,
}

impl Bound {
    async fn ask(environment: &Environment) -> Result<Self, DeviceError> {
        let portal = Portal::open(environment, GLOBAL_SHORTCUTS, 1).await?;
        let shortcuts = GlobalShortcuts::with_connection(portal.bus.clone())
            .await
            .map_err(refused)?;
        let session = shortcuts.create_session(Default::default()).await;
        let session = session.map_err(refused)?;
        let stop = NewShortcut::new("parar", "Parar de ser controlado").preferred_trigger(TRIGGER);
        let bound = shortcuts
            .bind_shortcuts(&session, &[stop], None, Default::default())
            .await;
        let bound = bound.and_then(|request| request.response());
        // Uma recusa anterior volta como sucesso, com o atalho sem tecla nenhuma.
        if !triggers(bound.map_err(refused)?.shortcuts()) {
            return Err(DeviceError::Declined);
        }
        Ok(Self { portal, session })
    }

    /// Só termina com um motivo.
    async fn follow(&mut self, listener: &Mutex<Listener>) -> Result<Infallible, DeviceError> {
        loop {
            let signal = self.portal.signal().await?;
            let phase = match signal.header().member().map(|member| member.as_str()) {
                Some("Activated") => Phase::Down,
                Some("Deactivated") => Phase::Up,
                Some("Closed") => return Err(DeviceError::Lost),
                Some("ShortcutsChanged") => {
                    let body = signal.body();
                    let changed = body.deserialize::<ShortcutsChanged>();
                    if !changed.is_ok_and(|changed| triggers(changed.shortcuts())) {
                        return Err(DeviceError::Lost);
                    }
                    continue;
                }
                _ => continue,
            };
            if let Listener::Sink(sink) = &*lock(listener) {
                sink.key(STOP, phase);
            }
        }
    }
}

/// Se o nosso único atalho tem uma tecla que o aciona.
fn triggers(shortcuts: &[Shortcut]) -> bool {
    shortcuts
        .iter()
        .any(|shortcut| !shortcut.trigger_description().is_empty())
}
