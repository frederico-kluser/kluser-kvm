//! Telas do aplicativo.
//!
//! Mostram o retrato do motor e devolvem pedidos. Guardam só o que a pessoa está digitando ou marcando. Nenhuma
//! regra de segurança depende delas: um pedido fora de hora é recusado pelo motor.

#![forbid(unsafe_code)]

mod home;
mod pairing;
mod parts;
mod session;
mod settings;
mod text;
mod theme;
mod window;

use std::time::{Duration, Instant};

use egui::{Context, Ui};
use kkvm_engine::{Command, Engine, Snapshot, Stage};
use kkvm_session::{PeerId, Role};

pub use text::parse_address;
pub use theme::apply as apply_theme;

/// Tamanho inicial da janela, em pontos.
pub const SIZE: [f32; 2] = [720.0, 640.0];
/// Menor janela em que tudo ainda cabe. Um notebook comum em escala de 200% tem espaço para ela.
pub const MIN_SIZE: [f32; 2] = [420.0, 320.0];

/// Depois de a tela mudar, um clique ainda pode ter sido para a anterior.
const SETTLE: Duration = Duration::from_millis(600);
/// Depois de uma sessão recebida, o motor também ignora cliques por um segundo: podem ser de quem controlava.
const HANDED_BACK: Duration = Duration::from_millis(1_100);

/// Aba da tela inicial.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Control,
    Receive,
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

/// Estado das telas entre um quadro e outro.
#[derive(Default)]
pub struct Screens {
    tab: Tab,
    scene: Scene,
    /// Até quando os botões que autorizam ficam desligados.
    calm: Option<Instant>,
    address: String,
    address_is_bad: bool,
    want_video: bool,
    newcomers: bool,
    nickname: Option<String>,
    renaming: Option<(PeerId, String)>,
    forgetting: Option<PeerId>,
    allow_input: bool,
    allow_video: bool,
    /// A tecla de saída desceu com esta janela na frente.
    key_is_down: bool,
}

impl Screens {
    /// Desenha a tela do momento e devolve o que a pessoa pediu.
    pub fn show(&mut self, ui: &mut Ui, view: &Snapshot) -> Vec<Command> {
        self.follow(view);
        let mut asks = Asks::new();
        match (&view.session, &view.pairing) {
            (Some(session), _) => self.session(ui, view, session, &mut asks),
            (None, Some(pairing)) => self.pairing(ui, pairing, &mut asks),
            (None, None) => self.home(ui, view, &mut asks),
        }
        asks
    }

    fn follow(&mut self, view: &Snapshot) {
        let scene = match (&view.session, &view.pairing) {
            (Some(session), _) => Scene::Session(session.role, session.stage),
            (None, Some(pairing)) => Scene::Pairing(!pairing.number.is_empty()),
            (None, None) => Scene::Home,
        };
        if scene == self.scene {
            return;
        }
        let was_controlled = matches!(self.scene, Scene::Session(Role::Receiver, _));
        let wait = match was_controlled && scene == Scene::Home {
            true => HANDED_BACK,
            false => SETTLE,
        };
        self.calm = Some(Instant::now() + wait);
        self.scene = scene;
        self.forgetting = None;
        self.key_is_down = false;
        if scene == Scene::Session(Role::Receiver, Stage::Invited) {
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
            self.engine.ask(command);
        }
    }

    /// O motor.
    pub fn engine(&self) -> &Engine {
        &self.engine
    }
}
