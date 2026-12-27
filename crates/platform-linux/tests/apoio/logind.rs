//! logind simulado: conta quando a sessão gráfica deixa de ser da pessoa.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};

use tokio::runtime::Runtime;
use zbus::connection::Builder;
use zbus::wire::{DynamicType, ObjectPath, OwnedObjectPath, Variant};
use zbus::{Connection, interface};

use super::PATIENCE;

const NAME: &str = "org.freedesktop.login1";
const MANAGER: &str = "/org/freedesktop/login1";
const USER: &str = "/org/freedesktop/login1/user/self";
const SESSION: &str = "/org/freedesktop/login1/session/_32";
const OTHER: &str = "/org/freedesktop/login1/session/_37";

pub struct Logind {
    bus: Connection,
    asked: Receiver<()>,
}

struct User;

#[interface(name = "org.freedesktop.login1.User")]
impl User {
    #[zbus(property)]
    async fn display(&self) -> (String, OwnedObjectPath) {
        ("2".into(), ObjectPath::try_from(SESSION).unwrap().into())
    }
}

struct Session {
    active: bool,
    locked: bool,
    asked: Sender<()>,
}

#[interface(name = "org.freedesktop.login1.Session")]
impl Session {
    #[zbus(property)]
    async fn active(&self) -> bool {
        let _ = self.asked.send(());
        self.active
    }

    #[zbus(property)]
    async fn locked_hint(&self) -> bool {
        self.locked
    }
}

impl Logind {
    pub fn start(runtime: &Runtime, address: &str, active: bool, locked: bool) -> Self {
        let (sender, asked) = channel();
        let session = Session {
            active,
            locked,
            asked: sender,
        };
        let bus = Builder::address(address)
            .serve_at(USER, User)
            .serve_at(SESSION, session)
            .name(NAME)
            .build();
        Self {
            bus: runtime.block_on(bus).unwrap(),
            asked,
        }
    }

    /// Espera quem observa ter se inscrito, o que ele faz antes de perguntar o estado.
    pub fn watched(&self) {
        let asked = self.asked.recv_timeout(PATIENCE);
        asked.expect("ninguém observa a sessão");
    }

    /// Emite um dos acontecimentos de [`EVENTS`].
    pub fn emit(&self, runtime: &Runtime, event: Event) {
        let changed = |name: &'static str, value: bool| {
            let changed = HashMap::from([(name, Variant::Bool(value))]);
            (
                "org.freedesktop.login1.Session",
                changed,
                Vec::<String>::new(),
            )
        };
        const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
        const OF_SESSION: &str = "org.freedesktop.login1.Session";
        const OF_MANAGER: &str = "org.freedesktop.login1.Manager";
        runtime.block_on(async {
            match event {
                Event::Lock => self.send(SESSION, OF_SESSION, "Lock", &()).await,
                Event::Locked => {
                    let body = changed("LockedHint", true);
                    self.send(SESSION, PROPERTIES, "PropertiesChanged", &body)
                        .await;
                }
                Event::Switched => {
                    let body = changed("Active", false);
                    self.send(SESSION, PROPERTIES, "PropertiesChanged", &body)
                        .await;
                }
                Event::Sleep => {
                    self.send(MANAGER, OF_MANAGER, "PrepareForSleep", &(true,))
                        .await;
                }
                Event::Harmless => {
                    self.send(OTHER, OF_SESSION, "Lock", &()).await;
                    self.send(SESSION, OF_SESSION, "Unlock", &()).await;
                    let body = changed("LockedHint", false);
                    self.send(SESSION, PROPERTIES, "PropertiesChanged", &body)
                        .await;
                    let body = changed("Active", false);
                    self.send(OTHER, PROPERTIES, "PropertiesChanged", &body)
                        .await;
                    self.send(MANAGER, OF_MANAGER, "PrepareForSleep", &(false,))
                        .await;
                }
            }
        });
    }

    async fn send(
        &self,
        path: &str,
        interface: &str,
        member: &str,
        body: &(impl serde::Serialize + DynamicType),
    ) {
        let sent = self
            .bus
            .emit_signal(None::<&str>, path, interface, member, body);
        sent.await.unwrap();
    }
}

/// O que o logind avisa.
#[derive(Clone, Copy, Debug)]
pub enum Event {
    /// Pedido para bloquear a tela.
    Lock,
    /// O bloqueador avisou que a tela está bloqueada.
    Locked,
    /// Outra sessão ou terminal passou para a frente.
    Switched,
    /// O computador vai suspender.
    Sleep,
    /// Coisas de outras sessões, ou que não tiram a sessão da pessoa.
    Harmless,
}

/// Tudo o que encerra.
pub const LEAVING: [Event; 4] = [Event::Lock, Event::Locked, Event::Switched, Event::Sleep];
