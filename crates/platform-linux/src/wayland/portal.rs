//! Conversa com o portal do desktop.

use ashpd::PortalError;
use ashpd::desktop::{Session, SessionPortal};
use futures_util::StreamExt;
use kkvm_platform::{DeviceError, Missing};
use zbus::message::Type;
use zbus::{Connection, MatchRule, Message, MessageStream};

use super::GOODBYE;
use crate::bus;
use crate::detect::Environment;

/// O que o adaptador precisa de uma interface do portal.
pub(super) struct Needs {
    interface: &'static str,
    /// Primeira versão que serve.
    oldest: u32,
    /// Propriedade com os dispositivos oferecidos, onde ela existe.
    devices: Option<(&'static str, u32)>,
}

pub(super) const INPUT_CAPTURE: Needs = Needs {
    interface: "org.freedesktop.portal.InputCapture",
    oldest: 1,
    devices: Some(("SupportedCapabilities", KEYBOARD_AND_POINTER)),
};

/// A versão 2 foi a primeira a entregar o fluxo EIS.
pub(super) const REMOTE_DESKTOP: Needs = Needs {
    interface: "org.freedesktop.portal.RemoteDesktop",
    oldest: 2,
    devices: Some(("AvailableDeviceTypes", KEYBOARD_AND_POINTER)),
};

/// Só o bit de monitor serve. Um portal apenas de janelas não basta.
pub(super) const SCREEN_CAST: Needs = Needs {
    interface: "org.freedesktop.portal.ScreenCast",
    oldest: 1,
    devices: Some(("AvailableSourceTypes", 1)),
};

pub(super) const GLOBAL_SHORTCUTS: Needs = Needs {
    interface: "org.freedesktop.portal.GlobalShortcuts",
    oldest: 1,
    devices: None,
};

/// Os dois portais de entrada numeram os dispositivos do mesmo jeito: teclado 1, ponteiro 2.
const KEYBOARD_AND_POINTER: u32 = 1 | 2;

const DESKTOP: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const BUS: &str = "org.freedesktop.DBus";

pub(super) async fn connect(environment: &Environment) -> Result<Connection, DeviceError> {
    // Sem barramento não há portal.
    let address = environment.session_bus.as_deref();
    let address = address.ok_or(DeviceError::Unsupported)?;
    bus::connect(address).await.ok_or(DeviceError::Unsupported)
}

impl Needs {
    /// Versão que o desktop oferece, ou o que falta nela. Só lê propriedades, o que também faz o
    /// barramento iniciar o portal.
    pub(super) async fn offered(&self, bus: &Connection) -> Result<u32, Missing> {
        let portal = bus::object(bus, DESKTOP, PATH, self.interface).await;
        let portal = portal.ok_or(Missing::PortalInterface)?;
        let version = portal.get_property::<u32>("version").await;
        let version = version.map_err(|_| Missing::PortalInterface)?;
        if version < self.oldest {
            return Err(Missing::PortalVersion);
        }
        if let Some((devices, required)) = self.devices {
            let devices = portal.get_property::<u32>(devices).await.unwrap_or(0);
            if devices & required != required {
                return Err(Missing::PortalInterface);
            }
        }
        Ok(version)
    }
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
    /// Abre a conversa, se o portal tem o que é preciso.
    pub(super) async fn open(
        environment: &Environment,
        needs: &Needs,
    ) -> Result<Self, DeviceError> {
        let bus = connect(environment).await?;
        let version = needs.offered(&bus).await;
        let version = version.map_err(|_| DeviceError::Unsupported)?;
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
        // O portal anuncia o que ele sabe fazer, e não o que o desktop por trás dele entrega.
        ashpd::Error::Portal(PortalError::ZBus(zbus::Error::FDO(error)))
            if matches!(*error, zbus::fdo::Error::UnknownMethod(_)) =>
        {
            DeviceError::Unsupported
        }
        _ => DeviceError::Lost,
    }
}
