//! A janela do sistema.

use std::error::Error;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use eframe::egui::{CentralPanel, Context, Ui, ViewportBuilder};
use eframe::wgpu::PresentMode;
use eframe::{CreationContext, Frame, NativeOptions, SurfaceConfig};
use kkvm_engine::{Config, Engine};
use kkvm_ui::{App, MIN_SIZE, SIZE, apply_theme, install_viewer};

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
    finish(run(SIZE, |cc| Ok(Box::new(Desktop::new(cc, config)?))))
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
struct Desktop(App);

impl Desktop {
    fn new(cc: &CreationContext<'_>, config: Config) -> Result<Self, Problem> {
        if let Some(state) = &cc.wgpu_render_state {
            install_viewer(state);
        }
        let ctx = cc.egui_ctx.clone();
        let engine = Engine::start(Config {
            notify: Arc::new(move || ctx.request_repaint()),
            ..config
        })?;
        Ok(Self(App::new(engine)))
    }
}

impl eframe::App for Desktop {
    fn logic(&mut self, ctx: &Context, _: &mut Frame) {
        self.0.logic(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut Frame) {
        self.0.ui(ui);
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
