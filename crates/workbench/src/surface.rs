//! O visor do aplicativo sobre uma superfície privada do wgpu, sem janela ou monitor.
use std::sync::Arc;

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::wgpu::{WgpuTestRenderer, create_render_state, default_wgpu_setup};
use egui_wgpu::RendererOptions;
use kkvm_engine::Snapshot;
use kkvm_lab::scene;
use kkvm_ui::{Screens, apply_theme, install_viewer};

use crate::window::control;

/// A tela recebida continua mudando por meio do `Screen` deste retrato.
/// O motor e o gerador de entrada têm suas próprias threads.
pub struct Surface(Harness<'static, ()>);

impl Surface {
    /// Abra o painel na etapa de controle com a imagem já negociada.
    pub fn new(view: Arc<Snapshot>) -> Self {
        let state = create_render_state(default_wgpu_setup(), RendererOptions::PREDICTABLE);
        install_viewer(&state);
        let mut screens = Screens::default();
        let panel = Harness::builder()
            .with_size(vec2(1960.0, 1280.0))
            .with_pixels_per_point(1.0)
            .with_context_setup(apply_theme)
            .renderer(WgpuTestRenderer::from_render_state(state))
            .build_ui(move |ui| {
                let _ = screens.show(ui, &view);
            });
        Self(panel)
    }

    /// Lê a cena sintética já desenhada, se houver um visor. A imagem
    /// não é gravada em disco.
    pub fn read(&mut self, label: &str) -> Option<(u32, (u32, u32))> {
        self.0.step();
        let image = self.0.render().expect("leitura da superfície de teste");
        let place = control(&self.0, label)?.rect().round();
        let size = (place.width() as u32, place.height() as u32);
        let number = scene::read(size, |x, y| {
            let [r, g, b, _] = image
                .get_pixel(place.left() as u32 + x, place.top() as u32 + y)
                .0;
            [r, g, b]
        })
        .expect("cena na superfície do visor");
        Some((number, size))
    }
}
