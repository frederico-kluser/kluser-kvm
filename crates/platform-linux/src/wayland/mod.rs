//! Compositor Wayland, alcançado só pelos portais do desktop e pelo fluxo EIS que eles entregam.
//!
//! Cada uso abre a própria conexão com o barramento. Quando ela fecha, inclusive porque este
//! processo morreu, o portal encerra a sessão, e o compositor devolve ou solta tudo.

mod capture;
mod gnome;
mod inject;
mod portal;
mod stream;
mod watch;

pub(crate) use capture::PortalCapture;
pub(crate) use inject::PortalInjector;
pub(crate) use watch::PortalWatch;

use std::cell::Cell;
use std::time::Duration;

use kkvm_platform::{Availability, Backend, Capability, Function, Missing};

use crate::detect::Environment;
use crate::linux::unavailable;
use crate::worker::ask;
use portal::{INPUT_CAPTURE, REMOTE_DESKTOP, SCREEN_CAST};

/// O barramento pode precisar iniciar o portal.
const ANSWER_LIMIT: Duration = Duration::from_secs(10);

/// Quanto cada despedida pode demorar quando o portal não responde. Uma captura se despede duas
/// vezes, e quem a encerra não pode ficar parado por meio segundo.
const GOODBYE: Duration = Duration::from_millis(200);

/// Situação dos recursos que passam pelos portais. Só lê propriedades: nenhuma pergunta aparece para a pessoa.
/// `mute` lembra que o portal não respondeu.
pub(crate) fn check(
    environment: &Environment,
    function: Function,
    mute: &Cell<bool>,
) -> Capability {
    let control = function == Function::Control;
    let (needs, limitations, ready, missing) = if function == Function::ShareScreen {
        (
            &SCREEN_CAST,
            &[][..],
            "Escolha um monitor no seletor do sistema a cada compartilhamento.",
            "Confira se o portal de compartilhamento da tela do seu desktop oferece monitores.",
        )
    } else if control {
        (
            &INPUT_CAPTURE,
            capture::LIMITATIONS,
            "O sistema vai pedir sua permissão. Depois, leve o ponteiro até a borda direita da \
             tela para começar.",
            "Este desktop não deixa controlar outro computador. O recurso existe a partir do GNOME \
             49 e do KDE Plasma 6.1.",
        )
    } else {
        (
            &REMOTE_DESKTOP,
            inject::LIMITATIONS,
            "O sistema vai pedir sua permissão ao começar.",
            "Este desktop não deixa receber comandos. O recurso existe a partir do GNOME 45 e do \
             KDE Plasma 6.1.",
        )
    };
    let environment = environment.clone();
    let question = move || async move {
        let bus = portal::connect(&environment).await.ok()?;
        let offered = needs.offered(&bus).await;
        if control && offered.is_ok() && !gnome::gives_back(&environment, &bus).await {
            return Some(Err(Missing::SystemVersion));
        }
        Some(offered)
    };
    let answer = match mute.get() {
        true => None,
        false => ask(ANSWER_LIMIT, question),
    };
    mute.set(answer.is_none());
    let version = match answer.unwrap_or(Err(Missing::PortalInterface)) {
        Ok(version) => version,
        Err(Missing::SystemVersion) => {
            return unavailable(function, Missing::SystemVersion, gnome::TOO_OLD);
        }
        Err(reason) => return unavailable(function, reason, missing),
    };
    Capability {
        function,
        // O portal pergunta a cada uso. Não há o que pedir antes, e só o uso responde.
        availability: Availability::Unverified,
        backend: Some(Backend::Portal { version }),
        limitations: limitations.to_vec(),
        help: Some(ready),
    }
}
