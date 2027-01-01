//! A janela do sistema.

use std::error::Error;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use eframe::egui::{CentralPanel, Context, Ui, ViewportBuilder, Window};
use eframe::wgpu::PresentMode;
use eframe::{CreationContext, Frame, NativeOptions, SurfaceConfig};
use kkvm_engine::{Config, Engine};
use kkvm_ui::{
    App, MIN_SIZE, SIZE, apply_theme, install_viewer, reduced_motion, set_reduced_motion,
};

use crate::folder::Folder;
use crate::start;

const NAME: &str = "Kluser KVM";
const ICON: &[u8] = include_bytes!("../../../packaging/kluser-kvm.png");

type Problem = Box<dyn Error + Send + Sync>;

/// Abre a janela e espera ela fechar. Um problema antes disso também vira janela: quem abriu pelo menu não vê
/// um terminal.
pub fn open(folder: Option<PathBuf>) -> ExitCode {
    let folder = match Folder::open(folder) {
        Ok(folder) => folder,
        Err(problem) => return tell(&problem.to_string()),
    };
    let config = match start::config(&folder) {
        Ok(config) => config,
        Err(problem) => return tell(&problem.to_string()),
    };
    finish(run(SIZE, |cc| {
        Ok(Box::new(Desktop::new(cc, config, folder)?))
    }))
}

/// Mostra um problema que impede o começo.
fn tell(problem: &str) -> ExitCode {
    eprintln!("{problem}");
    let message = Message(problem.to_owned());
    let _ = run([420.0, 200.0], |_| Ok(Box::new(message)));
    ExitCode::FAILURE
}

fn finish(result: eframe::Result) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => {
            eprintln!("Não foi possível abrir a janela. Verifique a sessão gráfica.");
            ExitCode::FAILURE
        }
    }
}

fn run<'a>(
    size: [f32; 2],
    create: impl FnOnce(&CreationContext<'_>) -> Result<Box<dyn eframe::App + 'a>, Problem> + 'a,
) -> eframe::Result {
    let icon = eframe::icon_data::from_png_bytes(ICON)
        .map_err(|error| eframe::Error::AppCreation(Box::new(error)))?;
    let mut options = NativeOptions {
        viewport: ViewportBuilder::default()
            .with_icon(icon)
            .with_title(NAME)
            .with_app_id("kluser-kvm")
            .with_inner_size(size)
            .with_min_inner_size(MIN_SIZE.map(|side| side.min(size[1]))),
        centered: true,
        system_font_fallback: false,
        ..NativeOptions::default()
    };
    // Esperar a vez de desenhar pararia a interface enquanto a janela está coberta, e o motor a tomaria por
    // travada. As telas só são desenhadas quando algo muda.
    options.wgpu_options.surface = SurfaceConfig {
        present_mode: PresentMode::AutoNoVsync,
        ..SurfaceConfig::LOW_LATENCY
    };
    let create = |cc: &CreationContext<'_>| {
        apply_theme(&cc.egui_ctx);
        create(cc)
    };
    eframe::run_native(NAME, options, Box::new(create))
}

#[test]
fn icone_da_janela() {
    let icon = eframe::icon_data::from_png_bytes(ICON).unwrap();
    assert_eq!((icon.width, icon.height), (128, 128));
}

/// O aplicativo.
struct Desktop {
    app: App,
    /// Mantém a instalação reservada durante toda a vida da janela.
    folder: Folder,
    reduced: bool,
    motion_save_failed: bool,
    #[cfg(target_os = "macos")]
    first_window: bool,
    #[cfg(target_os = "macos")]
    in_front: bool,
}

impl Desktop {
    fn new(cc: &CreationContext<'_>, mut config: Config, folder: Folder) -> Result<Self, Problem> {
        if let Some(state) = &cc.wgpu_render_state {
            install_viewer(state);
        }
        // Uma preferência ilegível não impede abrir a janela. Evite movimento na dúvida.
        let reduced = folder.reduced_motion().unwrap_or(true);
        set_reduced_motion(&cc.egui_ctx, reduced);
        let ctx = cc.egui_ctx.clone();
        config.settings.prefer_code();
        let receive = !config.settings.code_paused;
        let engine = Engine::start(Config {
            notify: Arc::new(move || ctx.request_repaint()),
            ..config
        })?;
        if receive {
            engine.ask(kkvm_engine::Command::CodeReception(true));
        }
        Ok(Self {
            app: App::new(engine),
            folder,
            reduced,
            motion_save_failed: false,
            #[cfg(target_os = "macos")]
            in_front: false,
            #[cfg(target_os = "macos")]
            first_window: !cfg!(test)
                && std::env::var_os("CI").is_none()
                && std::env::var_os("RUNNER_ENVIRONMENT").is_none()
                && std::env::var_os("KKVM_VM_DESCARTAVEL").is_none(),
        })
    }

    #[cfg(target_os = "macos")]
    fn permissions(&mut self, ctx: &Context) {
        use kkvm_engine::Command;
        use kkvm_platform::Function;

        let visible = ctx.input(|i| {
            let window = i.viewport();
            window.focused.unwrap_or(i.focused)
                && window.minimized != Some(true)
                && window.occluded != Some(true)
        });
        let returned = visible && !self.in_front;
        self.in_front = visible;
        let refresh = self.app.take_permission_refresh();
        if !visible || !(self.first_window || returned || refresh) {
            return;
        }
        let view = self.app.engine().view();
        if view.locked || view.session.is_some() || view.pairing.is_some() {
            return;
        }
        // O seletor de monitor funciona mesmo sem a permissão de gravação.
        // Consulte o processo da janela, que é quem compartilha a tela.
        if returned || refresh {
            self.app
                .set_screen_permission(kkvm_media_macos::screen_permission());
            ctx.request_repaint();
        }
        let engine = self.app.engine();
        let Some(abilities) = &view.abilities else {
            return;
        };
        if returned && !self.first_window && !refresh {
            engine.ask(Command::Diagnose);
        }
        if !std::mem::take(&mut self.first_window) || !self.folder.begin_permissions() {
            return;
        }
        // Acessibilidade é pedida pelo próprio agente que receberá os comandos.
        // Uma permissão já concedida pode aparecer como não verificável no Mac.
        if abilities.list.iter().any(|cap| {
            cap.function == Function::Receive
                && !cap.availability.is_ready()
                && cap.availability.can_request()
        }) {
            engine.ask(Command::Request(Function::Receive));
        }
        kkvm_media_macos::request_screen_permission();
    }
}

impl eframe::App for Desktop {
    fn logic(&mut self, ctx: &Context, _: &mut Frame) {
        self.app.logic(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut Frame) {
        self.app.ui(ui);
        let reduced = reduced_motion(ui.ctx());
        if self.reduced != reduced {
            self.reduced = reduced;
            self.motion_save_failed = self.folder.set_reduced_motion(reduced).is_err();
        }
        if self.motion_save_failed && self.app.engine().view().session.is_none() {
            Window::new("Preferência não salva")
                .open(&mut self.motion_save_failed)
                .collapsible(false)
                .resizable(false)
                .show(ui.ctx(), |ui| {
                    ui.label("O ajuste de movimento vale só nesta janela. Confira as permissões da pasta de dados.");
                });
        }
        #[cfg(target_os = "macos")]
        self.permissions(ui.ctx());
    }
}

/// Só um aviso.
struct Message(String);

impl eframe::App for Message {
    fn ui(&mut self, ui: &mut Ui, _: &mut Frame) {
        CentralPanel::default().show(ui, |ui| {
            ui.heading(NAME);
            ui.label(&self.0);
        });
    }
}
