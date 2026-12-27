//! Qual sessão gráfica existe de verdade, e onde ela está.

use std::path::PathBuf;

use kkvm_platform::SessionKind;

/// Endereços da sessão gráfica. São lidos uma vez e passados adiante, para que os testes usem
/// servidores próprios sem mexer nas variáveis do processo.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Environment {
    /// Servidor X11, como em `DISPLAY`.
    pub display: Option<String>,
    /// Soquete do compositor, já com caminho completo.
    pub wayland: Option<PathBuf>,
    /// Tipo declarado em `XDG_SESSION_TYPE`.
    pub session_type: Option<String>,
    /// Desktop declarado em `XDG_CURRENT_DESKTOP`, com um nome ou vários, como em `ubuntu:GNOME`.
    pub desktop: Option<String>,
    /// Barramento D-Bus da sessão, onde ficam os portais.
    pub session_bus: Option<String>,
    /// Barramento D-Bus do sistema, onde o logind avisa bloqueio e suspensão.
    pub system_bus: Option<String>,
}

impl Environment {
    /// Interpreta as variáveis lidas por `get`.
    pub fn from_vars(get: impl Fn(&str) -> Option<String>) -> Self {
        let get = |name: &str| get(name).filter(|value| !value.is_empty());
        let runtime = get("XDG_RUNTIME_DIR").map(PathBuf::from);
        Self {
            display: get("DISPLAY"),
            // Um nome simples é relativo a `XDG_RUNTIME_DIR`; sem ela, não aponta para nada.
            wayland: get("WAYLAND_DISPLAY").and_then(|name| match &runtime {
                _ if name.starts_with('/') => Some(PathBuf::from(name)),
                Some(dir) => Some(dir.join(name)),
                None => None,
            }),
            session_type: get("XDG_SESSION_TYPE"),
            desktop: get("XDG_CURRENT_DESKTOP"),
            session_bus: get("DBUS_SESSION_BUS_ADDRESS").or_else(|| {
                let dir = runtime.as_ref()?;
                Some(format!("unix:path={}", dir.join("bus").display()))
            }),
            system_bus: get("DBUS_SYSTEM_BUS_ADDRESS")
                .or_else(|| Some("unix:path=/run/dbus/system_bus_socket".into())),
        }
    }
}

impl Environment {
    /// Se o desktop se declara GNOME.
    pub fn declares_gnome(&self) -> bool {
        let names = self.desktop.as_deref().unwrap_or_default();
        names.split(':').any(|name| name == "GNOME")
    }
}

/// Se o GNOME desta versão devolve a entrada quando o fluxo da captura acaba. Até o 48, quem a devolve
/// é só um pedido ao portal, que pode não responder. Uma versão ilegível conta como antiga.
pub fn gnome_gives_back(version: &str) -> bool {
    let major = version.split('.').next().unwrap_or_default();
    major.parse::<u32>().is_ok_and(|major| major >= 49)
}

/// Servidor que atende em `DISPLAY`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XServer {
    /// Dono da tela e dos dispositivos.
    Native,
    /// XWayland, que só enxerga o que o compositor deixa.
    Xwayland,
}

/// O que foi observado, sem interpretação.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Observed {
    /// O compositor indicado aceitou conexão.
    pub compositor: bool,
    /// A sessão se declara Wayland.
    pub declared_wayland: bool,
    /// Servidor X11 que respondeu.
    pub x_server: Option<XServer>,
}

/// Decide a sessão. Qualquer sinal de Wayland vence: um `DISPLAY` presente quase sempre é o
/// XWayland, e usá-lo daria a impressão falsa de controlar a sessão inteira.
pub fn classify(observed: Observed) -> SessionKind {
    match observed {
        Observed {
            compositor: true, ..
        }
        | Observed {
            declared_wayland: true,
            ..
        }
        | Observed {
            x_server: Some(XServer::Xwayland),
            ..
        } => SessionKind::Wayland,
        Observed {
            x_server: Some(XServer::Native),
            ..
        } => SessionKind::X11,
        _ => SessionKind::None,
    }
}

#[cfg(target_os = "linux")]
impl Environment {
    /// Lê as variáveis do processo.
    pub fn current() -> Self {
        Self::from_vars(|name| std::env::var(name).ok())
    }

    /// Sessão gráfica real. Conecta e desconecta, sem pedir nada a ninguém.
    pub fn session(&self) -> SessionKind {
        let mut observed = Observed {
            compositor: self
                .wayland
                .as_ref()
                .is_some_and(|path| std::os::unix::net::UnixStream::connect(path).is_ok()),
            declared_wayland: self.session_type.as_deref() == Some("wayland"),
            x_server: None,
        };
        if classify(observed) == SessionKind::None {
            observed.x_server = self.display.as_deref().and_then(crate::x11::probe);
        }
        classify(observed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn environment(vars: &[(&str, &str)]) -> Environment {
        Environment::from_vars(|name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        })
    }

    #[test]
    fn soquete_do_compositor_segue_o_protocolo() {
        let dir = ("XDG_RUNTIME_DIR", "/run/user/1000");
        let simple = environment(&[dir, ("WAYLAND_DISPLAY", "wayland-1")]);
        assert_eq!(
            simple.wayland,
            Some(Path::new("/run/user/1000").join("wayland-1"))
        );
        let absolute = environment(&[dir, ("WAYLAND_DISPLAY", "/tmp/compositor")]);
        assert_eq!(absolute.wayland, Some("/tmp/compositor".into()));
        assert_eq!(
            environment(&[("WAYLAND_DISPLAY", "wayland-1")]).wayland,
            None
        );
        assert_eq!(environment(&[dir, ("WAYLAND_DISPLAY", "")]).wayland, None);
    }

    #[test]
    fn barramentos_tem_endereco_padrao() {
        let empty = environment(&[]);
        assert_eq!(empty.session_bus, None);
        assert!(empty.system_bus.is_some());
        let explicit = environment(&[
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
            ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/tmp/outro"),
        ]);
        assert_eq!(
            explicit.session_bus.as_deref(),
            Some("unix:path=/tmp/outro")
        );
    }

    #[test]
    fn gnome_e_reconhecido_entre_os_nomes_do_desktop() {
        let declares = |desktop| environment(&[("XDG_CURRENT_DESKTOP", desktop)]).declares_gnome();
        for desktop in ["GNOME", "ubuntu:GNOME", "GNOME-Classic:GNOME"] {
            assert!(declares(desktop), "{desktop}");
        }
        for desktop in ["", "KDE", "sway:wlroots", "GNOME-Flashback:Unity"] {
            assert!(!declares(desktop), "{desktop}");
        }
        assert!(!environment(&[]).declares_gnome());
    }

    #[test]
    fn gnome_so_devolve_sozinho_desde_o_49() {
        for version in ["49", "49.0", "50.1", "51.alpha", "100.2"] {
            assert!(gnome_gives_back(version), "{version}");
        }
        for version in [
            "48.7", "45.0", "48.rc", "3.38.4", "", "?", "-49", "4.9", "quarenta",
        ] {
            assert!(!gnome_gives_back(version), "{version}");
        }
    }

    #[test]
    fn qualquer_sinal_de_wayland_vence() {
        for x_server in [None, Some(XServer::Native), Some(XServer::Xwayland)] {
            for (compositor, declared_wayland) in [(true, false), (false, true), (true, true)] {
                let observed = Observed {
                    compositor,
                    declared_wayland,
                    x_server,
                };
                assert_eq!(classify(observed), SessionKind::Wayland, "{observed:?}");
            }
        }
    }

    #[test]
    fn xwayland_nunca_passa_por_x11() {
        let only = |x_server| {
            classify(Observed {
                x_server,
                ..Observed::default()
            })
        };
        assert_eq!(only(Some(XServer::Xwayland)), SessionKind::Wayland);
        assert_eq!(only(Some(XServer::Native)), SessionKind::X11);
        assert_eq!(only(None), SessionKind::None);
    }
}
