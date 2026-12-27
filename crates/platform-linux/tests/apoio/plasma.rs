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

use kkvm_platform::{Cancel, Injector, KeyUsage, Phase, Platform, ScrollUnit};
use kkvm_platform_linux::detect::Environment;
use kkvm_wire::SUBPIXEL;
use tokio::runtime::Runtime;
use zbus::Connection;
use zbus::connection::Builder;
use zbus::fdo::{DBusProxy, IntrospectableProxy};

use super::desktop::{Bus, Frozen};
use super::janela::LabWindow;
use super::{missing, until};

pub const WIDTH: i64 = 1_280;
pub const HEIGHT: i64 = 720;

const SOCKET: &str = "wayland-0";
const STORE: &str = "org.freedesktop.impl.portal.PermissionStore";
const KWIN: &str = "org.kde.KWin";
const PORTAL_KDE: &str = "org.freedesktop.impl.portal.desktop.kde";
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
        // Só neste desktop o portal do KDE oferece a entrada. Com `KDE_SESSION_VERSION`, o Qt
        // também procuraria o tema do KDE, e cai quando ele não está instalado.
        ("XDG_CURRENT_DESKTOP", "KDE"),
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
        Self::with_monitors(1)
    }

    /// Vários monitores ficam lado a lado, todos do mesmo tamanho.
    pub fn with_monitors(monitors: u8) -> Option<Self> {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let (Some(store), Some(kde), Some(portal)) = (
            service(STORE),
            service(PORTAL_KDE),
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
            // Um teclado com teclas mortas.
            (
                "kxkbrc",
                "[Layout]\nUse=true\nLayoutList=us\nVariantList=intl\n",
            ),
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
        let [width, height, monitors] =
            [WIDTH, HEIGHT, monitors.into()].map(|number| number.to_string());
        let screen = ["--width", &width, "--height", &height];
        let screens = ["--output-count", monitors.as_str()];
        let options = ["--virtual", "--no-lockscreen", "--socket", SOCKET];
        let options = [&options[..], &screen, &screens].concat();
        plasma.spawn("kwin", "kwin_wayland", &options);
        plasma.serves(KWIN);
        plasma.offers(
            KWIN,
            "/org/kde/KWin/EIS/InputCapture",
            "InputCaptureManager",
        );
        plasma.spawn("portal-kde", &kde, &[]);
        plasma.serves(PORTAL_KDE);
        // Ele assume o nome antes de publicar as interfaces, e o portal as lê uma vez só.
        plasma.offers(
            PORTAL_KDE,
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.impl.portal.InputCapture",
        );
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

    /// Espera um serviço publicar uma interface.
    fn offers(&self, service: &str, path: &str, interface: &str) {
        until(interface, || {
            self.runtime.block_on(async {
                let object = IntrospectableProxy::builder(&self.control)
                    .destination(service)
                    .path(path)
                    .build()
                    .await
                    .unwrap();
                let described = object.introspect().await;
                described.is_ok_and(|text| text.contains(interface))
            })
        });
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

    /// Derruba um dos programas da sessão.
    pub fn kill(&mut self, name: &str) {
        let child = self.children.iter_mut().find(|(other, _)| *other == name);
        let (_, child) = child.unwrap();
        child.kill().unwrap();
        child.wait().unwrap();
    }

    /// Para o barramento da sessão até descartar a guarda.
    pub fn freeze(&self) -> Frozen {
        self.bus.freeze()
    }

    /// Se o portal já ligou a barreira de uma captura.
    pub fn armed(&self) -> bool {
        read_to_string(self.log("portal-kde")).is_ok_and(|log| log.contains("Enable called"))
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

    pub fn wheel(&mut self, notches: i32) {
        let turn = self.0.scroll(0, notches * 120, ScrollUnit::Notch120);
        turn.unwrap();
    }

    /// Leva o ponteiro à última borda direita e insiste nela.
    pub fn cross(&mut self) {
        self.motion(10 * WIDTH, 0);
        self.motion(5, 0);
    }

    /// Aceita o pedido do sistema, se ele está na tela.
    pub fn accept(&mut self) {
        self.tap(ENTER);
    }

    /// Aceita o pedido do sistema e cruza a borda, até `begun` dizer que começou.
    pub fn begin(&mut self, mut begun: impl FnMut(Duration) -> bool) {
        until("captura no KDE", || {
            self.accept();
            self.cross();
            begun(Duration::from_millis(200))
        });
    }
}
