//! Bloqueio, troca e suspensão da sessão gráfica, contados pelo logind.
//!
//! Nem todo bloqueador de tela avisa o logind. Os do GNOME e do KDE Plasma avisam, e
//! `loginctl lock-session` vale para qualquer desktop.

use std::collections::HashMap;

use futures_util::StreamExt;
use kkvm_platform::DeviceError;
use zbus::message::Type;
use zbus::wire::{OwnedObjectPath, Variant};
use zbus::{MatchRule, Message, MessageStream};

use crate::bus;
use crate::worker::Worker;

const LOGIND: &str = "org.freedesktop.login1";
const MANAGER: &str = "/org/freedesktop/login1";
const USER: &str = "/org/freedesktop/login1/user/self";

/// Termina quando a sessão deixa de ser da pessoa: bloqueada, trocada ou prestes a suspender. Se já
/// começa assim, termina na hora. Termina também se o barramento cai depois disso, porque ninguém mais
/// avisaria. Sem logind, nunca termina.
pub(crate) async fn away(system_bus: Option<&str>) {
    if let Some(address) = system_bus
        && watch(address).await.is_some()
    {
        return;
    }
    std::future::pending().await
}

/// O mesmo para quem não vive em um runtime: chama `alarm`, uma vez, de outra thread.
pub(crate) fn guard(
    system_bus: Option<&str>,
    alarm: impl FnOnce() + Send + 'static,
) -> Result<Option<Worker>, DeviceError> {
    let Some(address) = system_bus.map(str::to_owned) else {
        return Ok(None);
    };
    Worker::spawn("kkvm-sessao", move |mut quit| async move {
        tokio::select! {
            biased;
            () = quit.asked() => {}
            () = away(Some(&address)) => alarm(),
        }
    })
    .map(Some)
}

async fn watch(address: &str) -> Option<()> {
    let bus = bus::connect(address).await?;
    let user = bus::object(&bus, LOGIND, USER, "org.freedesktop.login1.User").await?;
    // A sessão gráfica da pessoa, mesmo que este processo tenha nascido fora dela, como acontece
    // com o que o systemd do usuário inicia.
    let (_, path): (String, OwnedObjectPath) = user.get_property("Display").await.ok()?;
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(LOGIND)
        .path_namespace(MANAGER)
        .build()
        .ok()?;
    let mut signals = MessageStream::for_match_rule(rule, &bus, None).await.ok()?;
    // Só depois de inscrito, para não perder uma mudança no meio do caminho.
    let session = bus::object(&bus, LOGIND, &path, "org.freedesktop.login1.Session").await?;
    let active: bool = session.get_property("Active").await.ok()?;
    let locked: bool = session.get_property("LockedHint").await.unwrap_or(false);
    if !active || locked {
        return Some(());
    }
    while let Some(Ok(message)) = signals.next().await {
        if leaves(&message, &path) {
            break;
        }
    }
    Some(())
}

/// Se o sinal tira a sessão `session` da pessoa.
fn leaves(message: &Message, session: &str) -> bool {
    let header = message.header();
    let (Some(path), Some(member)) = (header.path(), header.member()) else {
        return false;
    };
    match (path.as_str(), member.as_str()) {
        (MANAGER, "PrepareForSleep") => message.body().deserialize::<bool>().unwrap_or(false),
        (path, "Lock") => path == session,
        (path, "PropertiesChanged") if path == session => {
            let body = message.body();
            let Ok((_, changed, _)) =
                body.deserialize::<(&str, HashMap<&str, Variant<'_>>, Vec<&str>)>()
            else {
                return false;
            };
            changed.get("Active") == Some(&Variant::Bool(false))
                || changed.get("LockedHint") == Some(&Variant::Bool(true))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use serde::Serialize;
    use zbus::wire::DynamicType;

    use super::*;

    const OURS: &str = "/org/freedesktop/login1/session/_32";
    const OTHER: &str = "/org/freedesktop/login1/session/_37";

    fn signal(path: &str, member: &str, body: &(impl Serialize + DynamicType)) -> Message {
        let signal = Message::signal(path, "org.freedesktop.login1.Session", member);
        signal.build(body).unwrap()
    }

    #[test]
    fn so_a_propria_sessao_e_a_suspensao_contam() {
        let changed = |path: &str, name: &str, value: bool| {
            let changed = HashMap::from([(name, Variant::Bool(value))]);
            let body = (
                "org.freedesktop.login1.Session",
                changed,
                Vec::<&str>::new(),
            );
            signal(path, "PropertiesChanged", &body)
        };
        let sleep = |begins: bool| signal(MANAGER, "PrepareForSleep", &(begins,));
        for message in [
            signal(OURS, "Lock", &()),
            changed(OURS, "LockedHint", true),
            changed(OURS, "Active", false),
            sleep(true),
        ] {
            assert!(leaves(&message, OURS), "{message:?}");
        }
        for message in [
            signal(OTHER, "Lock", &()),
            signal(OURS, "Unlock", &()),
            changed(OTHER, "LockedHint", true),
            changed(OTHER, "Active", false),
            changed(OURS, "LockedHint", false),
            changed(OURS, "Active", true),
            changed(OURS, "IdleHint", true),
            sleep(false),
        ] {
            assert!(!leaves(&message, OURS), "{message:?}");
        }
    }
}
