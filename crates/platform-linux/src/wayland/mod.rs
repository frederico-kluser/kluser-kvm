//! Compositor Wayland, alcançado só pelos portais do desktop e pelo fluxo EIS que eles entregam.
//!
//! Cada uso abre a própria conexão com o barramento. Quando ela fecha, inclusive porque este
//! processo morreu, o portal encerra a sessão, e o compositor devolve ou solta tudo.

mod capture;
mod inject;
mod portal;
mod stream;
mod watch;

pub(crate) use capture::PortalCapture;
pub(crate) use inject::PortalInjector;
pub(crate) use watch::PortalWatch;

use std::time::Duration;

use kkvm_platform::{Availability, Backend, Capability, Function, Missing};

use crate::detect::Environment;
use crate::linux::{not_built, unavailable};
use crate::worker::ask;
use portal::{INPUT_CAPTURE, KEYBOARD_AND_POINTER, REMOTE_DESKTOP};

/// O barramento pode precisar iniciar o portal.
const ANSWER_LIMIT: Duration = Duration::from_secs(10);

/// Quanto uma despedida pode demorar quando o portal não responde.
const GOODBYE: Duration = Duration::from_millis(500);

/// O que um portal oferece a uma função.
struct Offer {
    version: u32,
    devices: u32,
}

/// Situação de uma função. Só lê propriedades: nenhuma pergunta aparece para a pessoa.
pub(crate) fn check(environment: &Environment, function: Function) -> Capability {
    let (interface, devices, oldest, limitations, ready, missing) = match function {
        Function::Control => (
            INPUT_CAPTURE,
            "SupportedCapabilities",
            1,
            capture::LIMITATIONS,
            "O sistema vai pedir sua permissão. Depois, leve o ponteiro até a borda direita da \
             tela para começar.",
            "Este desktop não deixa controlar outro computador. O recurso existe a partir do GNOME \
             45 e do KDE Plasma 6.1.",
        ),
        Function::Receive => (
            REMOTE_DESKTOP,
            "AvailableDeviceTypes",
            portal::REMOTE_DESKTOP_WITH_EIS,
            inject::LIMITATIONS,
            "O sistema vai pedir sua permissão ao começar.",
            "Este desktop não deixa receber comandos. O recurso existe a partir do GNOME 45 e do \
             KDE Plasma 6.1.",
        ),
        Function::ShareScreen | Function::Discover => return not_built(function),
    };
    let environment = environment.clone();
    let offer = ask(ANSWER_LIMIT, move || async move {
        let bus = portal::connect(&environment).await.ok()?;
        Some(Offer {
            version: portal::property(&bus, interface, "version").await?,
            devices: portal::property(&bus, interface, devices).await?,
        })
    });
    match offer {
        Some(offer) if offer.version < oldest => {
            unavailable(function, Missing::PortalVersion, missing)
        }
        Some(offer) if offer.devices & KEYBOARD_AND_POINTER == KEYBOARD_AND_POINTER => Capability {
            function,
            // Cada uso é uma permissão nova, então nunca há uma concessão guardada.
            availability: Availability::NotRequested,
            backend: Some(Backend::Portal {
                version: offer.version,
            }),
            limitations: limitations.to_vec(),
            help: Some(ready),
        },
        _ => unavailable(function, Missing::PortalInterface, missing),
    }
}
