//! Conversa com o portal do desktop.

use ashpd::PortalError;
use ashpd::desktop::{Session, SessionPortal};
use futures_util::StreamExt;
use kkvm_platform::DeviceError;
use zbus::message::Type;
use zbus::{Connection, MatchRule, Message, MessageStream};

use super::GOODBYE;
use crate::bus;
use crate::detect::Environment;

pub(super) const INPUT_CAPTURE: &str = "org.freedesktop.portal.InputCapture";
pub(super) const REMOTE_DESKTOP: &str = "org.freedesktop.portal.RemoteDesktop";
pub(super) const GLOBAL_SHORTCUTS: &str = "org.freedesktop.portal.GlobalShortcuts";

/// Primeira versão do RemoteDesktop que entrega o fluxo EIS.
pub(super) const REMOTE_DESKTOP_WITH_EIS: u32 = 2;

/// Os dois portais de entrada numeram os dispositivos do mesmo jeito: teclado 1, ponteiro 2.
pub(super) const KEYBOARD_AND_POINTER: u32 = 1 | 2;

const DESKTOP: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const BUS: &str = "org.freedesktop.DBus";

pub(super) async fn connect(environment: &Environment) -> Result<Connection, DeviceError> {
    // Sem barramento não há portal.
    let address = environment.session_bus.as_deref();
    let address = address.ok_or(DeviceError::Unsupported)?;
    bus::connect(address).await.ok_or(DeviceError::Unsupported)
}

/// Lê uma propriedade numérica. `None` quando ninguém oferece a interface.
pub(super) async fn property(bus: &Connection, interface: &str, name: &str) -> Option<u32> {
    let portal = bus::object(bus, DESKTOP, PATH, interface).await?;
    portal.get_property(name).await.ok()
}

/// Uma conexão com o portal e os sinais que ele manda só para ela.
pub(super) struct Portal {
    pub(super) bus: Connection,
    /// Versão da interface pedida.
    pub(super) version: u32,
    /// Tudo em uma fila só, para manter a ordem em que o portal falou.
    signals: MessageStream,
    /// O portal saiu ou trocou de processo.
    owner: MessageStream,
}

impl Portal {
    /// Abre a conversa, se o portal oferece `interface` ao menos na versão `oldest`.
    pub(super) async fn open(
        environment: &Environment,
        interface: &str,
        oldest: u32,
    ) -> Result<Self, DeviceError> {
        let bus = connect(environment).await?;
        // Ler a versão também faz o barramento iniciar o portal.
        let version = property(&bus, interface, "version").await;
        let version = version
            .filter(|version| *version >= oldest)
            .ok_or(DeviceError::Unsupported)?;
        let (signals, owner) = subscribe(&bus).await.map_err(|_| DeviceError::Lost)?;
        Ok(Self {
            bus,
            version,
            signals,
            owner,
        })
    }

    /// Próximo sinal sobre as nossas sessões. Falha quando o portal some: elas foram junto.
    pub(super) async fn signal(&mut self) -> Result<Message, DeviceError> {
        loop {
            let message = tokio::select! {
                biased;
                message = self.signals.next() => message,
                _ = self.owner.next() => None,
            };
            let message = message.and_then(Result::ok).ok_or(DeviceError::Lost)?;
            // O portal fala de cada sessão só com quem a criou. Um aviso para todos não é dele.
            if message.header().destination().is_some() {
                return Ok(message);
            }
        }
    }

    /// Fecha a sessão e a conversa. O fim da conexão já bastaria, mas o portal só o percebe depois.
    pub(super) async fn close<T: SessionPortal>(self, session: &Session<T>) {
        let _ = tokio::time::timeout(GOODBYE, session.close()).await;
        let _ = self.bus.close().await;
    }
}

async fn subscribe(bus: &Connection) -> zbus::Result<(MessageStream, MessageStream)> {
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(BUS)
        .interface(BUS)
        .member("NameOwnerChanged")
        .arg(0, DESKTOP)
        .build()?;
    let owner = MessageStream::for_match_rule(rule, bus, None).await?;
    let names = zbus::fdo::DBusProxy::new(bus).await?;
    let sender = names.get_name_owner(DESKTOP.try_into()?).await?;
    // O nome único, porque a biblioteca não confere o remetente quando a regra usa o conhecido.
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(sender)
        .build()?;
    Ok((MessageStream::for_match_rule(rule, bus, None).await?, owner))
}

/// Por que um pedido ao portal não deu certo.
pub(super) fn refused(error: ashpd::Error) -> DeviceError {
    match error {
        ashpd::Error::Response(_) | ashpd::Error::Portal(PortalError::Cancelled(_)) => {
            DeviceError::Declined
        }
        ashpd::Error::Portal(PortalError::NotAllowed(_) | PortalError::NotFound(_))
        | ashpd::Error::RequiresVersion(..)
        | ashpd::Error::PortalNotFound(_) => DeviceError::Unsupported,
        _ => DeviceError::Lost,
    }
}
