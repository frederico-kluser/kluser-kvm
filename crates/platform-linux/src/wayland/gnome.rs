//! O GNOME anterior ao 49 não percebe que o fluxo da captura acabou. Quem devolve a entrada ali é um
//! pedido ao portal e, se ele travar, a tecla de saída não devolve nada. Por isso, controlar outro
//! computador fica recusado, e a dúvida conta como recusa.

use zbus::Connection;
use zbus::fdo::DBusProxy;

use crate::bus;
use crate::detect::{Environment, gnome_gives_back};

pub(super) const TOO_OLD: &str = "No GNOME, controlar outro computador exige a versão 49 ou mais nova, \
     que não foi confirmada aqui. Nas anteriores, a tecla de saída poderia não devolver o teclado e \
     o mouse.";

const SHELL: &str = "org.gnome.Shell";
/// A captura do Mutter, o compositor do GNOME e de outros desktops.
const MUTTER: &str = "org.gnome.Mutter.InputCapture";

/// Se este desktop devolve a entrada sem depender do portal.
pub(super) async fn gives_back(environment: &Environment, bus: &Connection) -> bool {
    ask(environment, bus).await.unwrap_or(false)
}

async fn ask(environment: &Environment, bus: &Connection) -> zbus::Result<bool> {
    let names = DBusProxy::new(bus).await?;
    if !names.name_has_owner(SHELL.try_into()?).await? {
        // Sem o Shell ninguém diz a versão, e perguntar poderia iniciar outro.
        let mutter = names.name_has_owner(MUTTER.try_into()?).await?;
        return Ok(!mutter && !environment.declares_gnome());
    }
    let Some(shell) = bus::object(bus, SHELL, "/org/gnome/Shell", SHELL).await else {
        return Ok(false);
    };
    let version: String = shell.get_property("ShellVersion").await?;
    Ok(gnome_gives_back(&version))
}
