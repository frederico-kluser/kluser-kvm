//! Sessão do KDE Plasma com os programas de verdade e nenhuma tela: o KWin roda virtual, com os
//! portais que vêm com ele. Barramento, pastas e permissões são só do teste, então nada muda na
//! sessão de quem o roda.

use std::fs::{File, Permissions, create_dir_all, read_to_string};
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use kkvm_platform::{Cancel, Injector, KeyUsage, Phase, Platform};
use kkvm_platform_linux::detect::Environment;
use kkvm_wire::SUBPIXEL;
use tokio::runtime::Runtime;
use zbus::Connection;
use zbus::connection::Builder;
use zbus::fdo::{DBusProxy, IntrospectableProxy};

use super::desktop::Bus;
use super::janela::LabWindow;
use super::{missing, until};

pub const WIDTH: i64 = 1_280;
pub const HEIGHT: i64 = 720;

const SOCKET: &str = "wayland-0";
const STORE: &str = "org.freedesktop.impl.portal.PermissionStore";
const ENTER: KeyUsage = KeyUsage::keyboard(0x28);

pub struct Plasma {
    children: Vec<(&'static str, Child)>,
    vars: Vec<(&'static str, String)>,
    home: PathBuf,
    runtime: Runtime,
    control: Connection,
    bus: Bus,
}

/// Programa que o sistema registrou para um serviço do barramento.
fn service(name: &str) -> Option<String> {
    let file = format!("/usr/share/dbus-1/services/{name}.service");
    let text = read_to_string(file).ok()?;
    let line = text.lines().find_map(|line| line.strip_prefix("Exec="));
    Some(line?.to_owned())
}

/// Nada vem de quem roda o teste, fora o caminho dos programas.
fn vars(home: &Path, bus: &Bus) -> Vec<(&'static str, String)> {
    let mut vars = vec![
        ("PATH", std::env::var("PATH").unwrap_or_default()),
        ("HOME", home.display().to_string()),
        ("DBUS_SESSION_BUS_ADDRESS", bus.address.clone()),
    ];
    for (name, folder) in [
        ("XDG_RUNTIME_DIR", "run"),
        ("XDG_CONFIG_HOME", "config"),
        ("XDG_DATA_HOME", "data"),
        ("XDG_CACHE_HOME", "cache"),
        ("XDG_STATE_HOME", "state"),
    ] {
        let folder = home.join(folder);
        create_dir_all(&folder).unwrap();
        std::fs::set_permissions(&folder, Permissions::from_mode(0o700)).unwrap();
        vars.push((name, folder.display().to_string()));
    }
    let fixed = [
        ("WAYLAND_DISPLAY", SOCKET),
        ("XDG_SESSION_TYPE", "wayland"),
        ("XDG_CURRENT_DESKTOP", "KDE"),
        ("KDE_FULL_SESSION", "true"),
        ("KDE_SESSION_VERSION", "6"),
        ("LANG", "C.UTF-8"),
        // Sem um terminal, o Qt escreveria no registro do sistema.
        ("QT_FORCE_STDERR_LOGGING", "1"),
        // Sem placa de vídeo, todos desenham na memória.
        ("KWIN_COMPOSE", "Q"),
        ("QT_QUICK_BACKEND", "software"),
        // O portal só pode usar as interfaces internas do KWin se o índice de aplicativos já
        // existir, e isso nada tem a ver com o que os testes provam.
        ("KWIN_WAYLAND_NO_PERMISSION_CHECKS", "1"),
        (
            "QT_LOGGING_RULES",
            "xdp-kde*=true;kwin_inputcapture=true;kwin_libeis=true",
        ),
    ];
    vars.extend(fixed.map(|(name, value)| (name, value.to_owned())));
    vars
}

impl Plasma {
    pub fn start() -> Option<Self> {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let (Some(store), Some(kde), Some(portal)) = (
            service(STORE),
            service("org.freedesktop.impl.portal.desktop.kde"),
            service("org.freedesktop.portal.Desktop"),
        ) else {
            missing("xdg-desktop-portal-kde");
            return None;
        };
        let bus = Bus::start()?;
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("kkvm-plasma-{}-{count}", std::process::id());
        let home = std::env::temp_dir().join(name);
        let vars = vars(&home, &bus);
        let config = home.join("config");
        create_dir_all(config.join("xdg-desktop-portal")).unwrap();
        for (file, text) in [
            (
                "xdg-desktop-portal/portals.conf",
                "[preferred]\ndefault=kde\n",
            ),
            ("kwinrc", "[Windows]\nFocusStealingPreventionLevel=0\n"),
            ("kdeglobals", "[KDE]\nAnimationDurationFactor=0\n"),
        ] {
            std::fs::write(config.join(file), text).unwrap();
        }
        let runtime = Runtime::new().unwrap();
        let control = runtime.block_on(async {
            let builder = Builder::address(bus.address.as_str());
            builder.build().await.unwrap()
        });
        let mut plasma = Self {
            children: Vec::new(),
            vars,
            home,
            runtime,
            control,
            bus,
        };
        plasma.spawn("permissoes", &store, &[]);
        plasma.serves(STORE);
        let (width, height) = (WIDTH.to_string(), HEIGHT.to_string());
        let size = ["--width", &width, "--height", &height];
        let options = ["--virtual", "--no-lockscreen", "--socket", SOCKET];
        plasma.spawn("kwin", "kwin_wayland", &[&options[..], &size].concat());
        plasma.serves("org.kde.KWin");
        until("captura de entrada no KWin", || plasma.captures());
        plasma.spawn("portal-kde", &kde, &[]);
        plasma.serves("org.freedesktop.impl.portal.desktop.kde");
        plasma.spawn("portal", &portal, &["--verbose"]);
        plasma.serves("org.freedesktop.portal.Desktop");
        // O KDE documenta esta permissão para máquinas sem ninguém na frente. Aqui ela só vale no
        // barramento e nas pastas do teste.
        let permission = ("kde-authorized", true, "remote-desktop", "", vec!["yes"]);
        plasma.runtime.block_on(async {
            plasma
                .control
                .call_method(
                    Some(STORE),
                    "/org/freedesktop/impl/portal/PermissionStore",
                    Some(STORE),
                    "SetPermission",
                    &permission,
                )
                .await
                .unwrap();
        });
        Some(plasma)
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .env_clear()
            .envs(self.vars.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::null());
        command
    }

    fn spawn(&mut self, name: &'static str, program: &str, args: &[&str]) {
        let log = File::create(self.log(name)).unwrap();
        let child = self
            .command(program)
            .args(args)
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn();
        let child = child.unwrap_or_else(|error| panic!("{program}: {error}"));
        self.children.push((name, child));
    }

    fn log(&self, name: &str) -> PathBuf {
        self.home.join(format!("{name}.log"))
    }

    /// Espera o último programa iniciado assumir o nome dele no barramento.
    fn serves(&mut self, name: &str) {
        let (program, child) = self.children.last_mut().unwrap();
        until(name, || {
            if let Some(status) = child.try_wait().unwrap() {
                panic!("{program} terminou antes da hora: {status}");
            }
            self.runtime.block_on(async {
                let bus = DBusProxy::new(&self.control).await.unwrap();
                bus.name_has_owner(name.try_into().unwrap()).await.unwrap()
            })
        });
    }

    fn captures(&self) -> bool {
        self.runtime.block_on(async {
            let builder = IntrospectableProxy::builder(&self.control)
                .destination("org.kde.KWin")
                .path("/org/kde/KWin/EIS/InputCapture");
            let object = builder.build().await.unwrap();
            let described = object.introspect().await;
            described.is_ok_and(|text| text.contains("InputCaptureManager"))
        })
    }

    pub fn environment(&self) -> Environment {
        Environment::from_vars(|name| {
            let found = self.vars.iter().find(|(var, _)| *var == name);
            found.map(|(_, value)| value.clone())
        })
    }

    pub fn platform(&self) -> Box<dyn Platform> {
        kkvm_platform_linux::open(self.environment())
    }

    /// Teclado e mouse da pessoa. O KWin só anuncia que há teclado depois disto.
    pub fn hands(&self) -> Hands {
        Hands(self.platform().injector(&Cancel::default()).unwrap())
    }

    /// Aplicativo comum, na tela inteira e com o foco.
    pub fn window(&self) -> LabWindow {
        let var = |name: &'static str| {
            let found = self.vars.iter().find(|(var, _)| *var == name);
            (name, found.unwrap().1.as_str())
        };
        let vars = [var("XDG_RUNTIME_DIR"), var("WAYLAND_DISPLAY")];
        let window = LabWindow::open(&vars, &["--tela-cheia"]);
        window.until("foco 1");
        window
    }

    /// Servidor X11 dentro da sessão, como o que atende programas antigos. Devolve o endereço.
    pub fn xwayland(&mut self) -> String {
        let log = File::create(self.log("xwayland")).unwrap();
        let mut child = self
            .command("Xwayland")
            .args(["-displayfd", "1", "-shm"])
            .stdout(Stdio::piped())
            .stderr(log)
            .spawn()
            .unwrap();
        let mut number = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut number)
            .unwrap();
        self.children.push(("xwayland", child));
        let number: u32 = number.trim().parse().expect("o Xwayland não subiu");
        format!(":{number}")
    }
}

/// TEMPORÁRIO: descobre com que ambiente o KWin sobe.
pub fn variants() -> String {
    let mut report = String::new();
    let bus = Bus::start().unwrap();
    let home = std::env::temp_dir().join(format!("kkvm-variantes-{}", std::process::id()));
    let full = vars(&home, &bus);
    let kde = [
        "XDG_CURRENT_DESKTOP",
        "KDE_FULL_SESSION",
        "KDE_SESSION_VERSION",
    ];
    let without = |names: &[&str]| -> Vec<(&'static str, String)> {
        full.iter()
            .filter(|(name, _)| !names.contains(name))
            .cloned()
            .collect()
    };
    let with = |mut vars: Vec<(&'static str, String)>, name, value: &str| {
        vars.push((name, value.to_owned()));
        vars
    };
    let no_kde = without(&kde);
    let mut gl = kde.to_vec();
    gl.push("KWIN_COMPOSE");
    let cases = [
        ("completo", full.clone()),
        ("sem kde", no_kde.clone()),
        ("sem kde, opengl", without(&gl)),
        (
            "sem kde, sem socket",
            without(&["WAYLAND_DISPLAY", kde[0], kde[1], kde[2]]),
        ),
        (
            "sem kde, adwaita",
            with(no_kde.clone(), "XCURSOR_THEME", "Adwaita"),
        ),
        ("sem kde, usuario", with(no_kde.clone(), "USER", "runner")),
        ("sem barramento", without(&["DBUS_SESSION_BUS_ADDRESS"])),
    ];
    let args = ["--virtual", "--no-lockscreen", "--socket", "wayland-9"];
    for (name, vars) in cases {
        let log = home.join("variante.log");
        let out = File::create(&log).unwrap();
        let mut child = Command::new("kwin_wayland")
            .env_clear()
            .envs(vars.iter().map(|(name, value)| (name, value)))
            .args(args)
            .stdout(out.try_clone().unwrap())
            .stderr(out)
            .spawn()
            .unwrap();
        let mut status = None;
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(100));
            status = child.try_wait().unwrap();
            if status.is_some() {
                break;
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        let text = read_to_string(&log).unwrap_or_default();
        report += &format!("=== {name}: {status:?}\n{text}\n");
    }
    for (name, vars) in [("completo", full.clone()), ("sem kde", no_kde)] {
        let traced = Command::new("timeout")
            .env_clear()
            .envs(vars.iter().map(|(name, value)| (name, value)))
            .args([
                "40",
                "gdb",
                "-batch",
                "-ex",
                "run",
                "-ex",
                "bt 30",
                "--args",
                "kwin_wayland",
            ])
            .args(args)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&traced.stdout).into_owned();
        let errors = String::from_utf8_lossy(&traced.stderr).into_owned();
        report += &format!("=== gdb {name}\n{text}\n{errors}\n");
    }
    report
}

impl Drop for Plasma {
    fn drop(&mut self) {
        while let Some((name, mut child)) = self.children.pop() {
            let _ = child.kill();
            let _ = child.wait();
            if std::thread::panicking() {
                let log = read_to_string(self.log(name)).unwrap_or_default();
                let lines: Vec<&str> = log.lines().collect();
                let tail = &lines[lines.len().saturating_sub(60)..];
                eprintln!("--- {name}\n{}", tail.join("\n"));
            }
        }
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

/// As mãos da pessoa: outra sessão do portal, que o KDE aceita sem perguntar.
pub struct Hands(pub Box<dyn Injector>);

impl Hands {
    pub fn press(&mut self, key: KeyUsage) {
        self.0.key(key, Phase::Down, false).unwrap();
    }

    pub fn release(&mut self, key: KeyUsage) {
        self.0.key(key, Phase::Up, false).unwrap();
    }

    pub fn tap(&mut self, key: KeyUsage) {
        self.press(key);
        self.release(key);
    }

    pub fn click(&mut self, button: u8) {
        self.0.button(button, Phase::Down).unwrap();
        self.0.button(button, Phase::Up).unwrap();
    }

    pub fn motion(&mut self, dx: i64, dy: i64) {
        self.0.move_by(dx * SUBPIXEL, dy * SUBPIXEL).unwrap();
    }

    /// Leva o ponteiro à borda direita e insiste nela.
    pub fn cross(&mut self) {
        self.motion(WIDTH, 0);
        self.motion(5, 0);
    }

    /// Aceita o pedido do sistema com Enter e cruza a borda, até `begun` dizer que começou.
    pub fn begin(&mut self, mut begun: impl FnMut(Duration) -> bool) {
        until("captura no KDE", || {
            self.tap(ENTER);
            self.cross();
            begun(Duration::from_millis(200))
        });
    }
}
