//! Telas do aplicativo.
//!
//! Mostram o retrato do motor e devolvem pedidos. Guardam só o que a pessoa está digitando ou marcando. Nenhuma
//! regra de segurança depende delas: um pedido fora de hora é recusado pelo motor.

#![forbid(unsafe_code)]

mod code;
mod home;
mod icons;
mod internet;
mod motion;
mod pairing;
mod parts;
mod report;
mod session;
mod settings;
mod start;
mod text;
mod theme;
mod viewer;
mod window;

use std::time::{Duration, Instant};

use egui::{Context, Ui, ViewportCommand};
use kkvm_engine::{Command, Engine, Snapshot, Stage};
use kkvm_session::{PeerId, Role};

pub use motion::{reduced_motion, set_reduced_motion};
pub use report::{report, version};
pub use text::parse_address;
pub use theme::apply as apply_theme;
pub use viewer::install_viewer;

/// Tamanho inicial da janela, em pontos.
pub const SIZE: [f32; 2] = [720.0, 640.0];
/// Menor janela em que tudo ainda cabe. Um notebook comum em escala de 200% tem espaço para ela.
pub const MIN_SIZE: [f32; 2] = [420.0, 320.0];

/// Depois de a tela mudar, um clique ainda pode ter sido para a anterior.
const SETTLE: Duration = Duration::from_millis(600);

/// Aba da tela inicial.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Start,
    Control,
    Receive,
    Internet,
    Settings,
}

/// O que ocupa a tela.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Scene {
    #[default]
    Home,
    /// `true` quando o número já pode ser comparado.
    Pairing(bool),
    Session(Role, Stage),
}

/// Pedidos feitos em um quadro.
type Asks = Vec<Command>;

/// Entre o clique em começar e o pedido ao motor, quando há imagem.
struct Start {
    since: Instant,
    asked: bool,
}

/// Estado das telas entre um quadro e outro.
#[derive(Default)]
pub struct Screens {
    tab: Tab,
    internet: internet::Form,
    scene: Scene,
    /// Até quando os botões que autorizam ficam desligados.
    calm: Option<Instant>,
    local: start::Local,
    /// Consulta feita pelo aplicativo no Mac, separada do seletor de monitor.
    screen_permission: Option<bool>,
    refresh_permissions: bool,
    address: String,
    address_is_bad: bool,
    want_video: bool,
    /// Começar vendo a imagem ampliada, sem ativar teclado e mouse.
    viewing: bool,
    newcomers: bool,
    nickname: Option<String>,
    renaming: Option<(PeerId, String)>,
    forgetting: Option<PeerId>,
    /// Confirmação local por par. A imagem começa sempre desmarcada.
    authorizing: Option<(PeerId, bool)>,
    remember_screen: bool,
    allow_input: bool,
    allow_video: bool,
    /// A tecla de saída desceu com esta janela na frente.
    key_is_down: bool,
    viewer: viewer::Viewer,
    start: Option<Start>,
    /// Começar não aumenta a janela.
    keep_size: bool,
    /// A janela foi aumentada daqui, e volta ao tamanho de antes no fim.
    grown: bool,
}

impl Screens {
    /// Desenha a tela do momento e devolve o que a pessoa pediu.
    pub fn show(&mut self, ui: &mut Ui, view: &Snapshot) -> Vec<Command> {
        if view
            .online
            .as_ref()
            .is_none_or(|online| online.stage != kkvm_engine::AccessStage::Code)
        {
            self.internet.clear_code();
        }
        self.follow(ui.ctx(), view);
        let mut asks = Asks::new();
        match (&view.session, &view.pairing) {
            (Some(session), _) => self.session(ui, view, session, &mut asks),
            (None, Some(pairing)) => self.pairing(ui, pairing, &mut asks),
            (None, None) => self.home(ui, view, &mut asks),
        }
        if let Some([width, height]) = self.viewer.settle() {
            // Antes dos outros: começar depende de o motor já saber o tamanho da imagem.
            asks.insert(0, Command::Canvas { width, height });
        }
        asks
    }

    fn follow(&mut self, ctx: &Context, view: &Snapshot) {
        let scene = match (&view.session, &view.pairing) {
            (Some(session), _) => Scene::Session(session.role, session.stage),
            (None, Some(pairing)) => Scene::Pairing(!pairing.number.is_empty()),
            (None, None) => Scene::Home,
        };
        if scene == self.scene {
            return;
        }
        self.calm = Some(Instant::now() + SETTLE);
        self.scene = scene;
        if scene == Scene::Home {
            self.viewing = false;
        }
        self.forgetting = None;
        self.authorizing = None;
        self.key_is_down = false;
        self.start = None;
        if self.grown && view.session.is_none() {
            self.grown = false;
            ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
        }
        if scene == Scene::Session(Role::Receiver, Stage::Invited) {
            self.remember_screen = false;
            self.allow_input = true;
            // A imagem só sai daqui se a pessoa marcar.
            self.allow_video = false;
        }
    }

    /// Se a tela já está aí há tempo bastante para um clique ser sobre ela.
    fn is_settled(&self, ctx: &Context) -> bool {
        let left = self
            .calm
            .map(|until| until.saturating_duration_since(Instant::now()));
        match left {
            Some(left) if !left.is_zero() => {
                ctx.request_repaint_after(left);
                false
            }
            _ => true,
        }
    }
}

/// O motor com as telas dele, para uma janela de verdade ou de ensaio.
pub struct App {
    engine: Engine,
    screens: Screens,
    window: window::Window,
}

impl App {
    /// Liga as telas a um motor já iniciado. As cores são aplicadas à parte, com [`apply_theme`].
    pub fn new(engine: Engine) -> Self {
        Self {
            engine,
            screens: Screens::default(),
            window: window::Window::default(),
        }
    }

    /// Informa se o macOS concedeu a Gravação de Tela ao próprio aplicativo.
    pub fn set_screen_permission(&mut self, granted: bool) {
        self.screens.screen_permission = Some(granted);
    }

    /// Consome o pedido da pessoa para consultar novamente as permissões do aplicativo.
    pub fn take_permission_refresh(&mut self) -> bool {
        std::mem::take(&mut self.screens.refresh_permissions)
    }

    /// Uma volta do laço da janela, esteja ela visível ou não. É o que prova ao motor que a interface está viva.
    pub fn logic(&mut self, ctx: &Context) {
        self.engine.beat();
        let view = self.engine.view();
        if let Some(command) = self.window.follow(ctx, &view) {
            self.engine.ask(command);
        }
    }

    /// Desenha.
    pub fn ui(&mut self, ui: &mut Ui) {
        let view = self.engine.view();
        for command in self.screens.show(ui, &view) {
            if matches!(command, Command::Diagnose) {
                self.screens.refresh_permissions = true;
            }
            self.engine.ask(command);
        }
    }

    /// O motor.
    pub fn engine(&self) -> &Engine {
        &self.engine
    }
}
