//! Peças repetidas nas telas.

use egui::{
    Align, Button, CentralPanel, Color32, Frame, Label, Layout, Rect, Response, RichText,
    ScrollArea, Stroke, Ui, UiBuilder, pos2, vec2,
};

use crate::theme::palette;

/// Largura do conteúdo. Linhas mais longas cansam a leitura.
const COLUMN: f32 = 624.0;

/// Peso de um botão.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    /// O passo seguinte.
    Primary,
    /// Encerrar.
    Danger,
    Plain,
}

/// Peso de um aviso. O texto diz o mesmo que a cor.
#[derive(Clone, Copy)]
pub(crate) enum Tone {
    Plain,
    Good,
    Warning,
    Danger,
}

impl Tone {
    fn color(self, ui: &Ui) -> Color32 {
        let colors = palette(ui);
        match self {
            Self::Plain => colors.line,
            Self::Good => colors.good,
            Self::Warning => colors.warning,
            Self::Danger => colors.danger,
        }
    }
}

/// Coluna central, com rolagem quando a janela é pequena.
pub(crate) fn page(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    CentralPanel::default().show(ui, |ui| {
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let all = ui.available_rect_before_wrap();
            // A barra de rolagem não cobre o conteúdo.
            let width = (all.width() - 12.0).min(COLUMN);
            let corner = pos2(all.center().x - width / 2.0, all.top() + 8.0);
            let column = Rect::from_min_size(corner, vec2(width, all.height()));
            ui.scope_builder(UiBuilder::new().max_rect(column), |ui| {
                add(ui);
                ui.add_space(16.0);
            });
        });
    });
}

pub(crate) fn button(ui: &mut Ui, look: Look, enabled: bool, text: &str) -> bool {
    draw(ui, look, enabled, text).clicked()
}

/// Botão que se repete em uma lista: o leitor de tela diz também de quem ele é.
pub(crate) fn button_for(ui: &mut Ui, look: Look, enabled: bool, text: &str, whose: &str) -> bool {
    draw(ui, look, enabled, text)
        .accessible_name(format!("{text}: {whose}"))
        .clicked()
}

fn draw(ui: &mut Ui, look: Look, enabled: bool, text: &str) -> Response {
    let colors = palette(ui);
    let (fill, ink) = match look {
        Look::Primary => (colors.accent, colors.on_accent),
        Look::Danger => (colors.danger, colors.on_danger),
        Look::Plain => return ui.add_enabled(enabled, Button::new(text)),
    };
    let button = Button::new(RichText::new(text).color(ink)).fill(fill);
    let shown = ui.scope(|ui| {
        // A cor já separa este botão do fundo. O contorno fica para mostrar onde o teclado está.
        ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::NONE;
        ui.add_enabled(enabled, button)
    });
    shown.inner
}

pub(crate) fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let colors = palette(ui);
    let frame = Frame::new()
        .fill(colors.card)
        .stroke(Stroke::new(1.0, colors.line))
        .corner_radius(12)
        .inner_margin(14);
    let shown = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui)
    });
    shown.inner
}

/// Título da tela, com uma frase que diz para que ela serve.
pub(crate) fn heading(ui: &mut Ui, title: &str, purpose: &str) {
    ui.heading(title);
    weak(ui, purpose);
}

/// Título de um grupo.
pub(crate) fn section(ui: &mut Ui, title: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new(title).strong());
}

pub(crate) fn weak(ui: &mut Ui, text: impl Into<String>) {
    let ink = palette(ui).weak;
    ui.add(Label::new(RichText::new(text).color(ink)).wrap());
}

/// Aviso com a cor na borda.
pub(crate) fn note(ui: &mut Ui, tone: Tone, text: &str) {
    framed(ui, tone, |ui| {
        ui.label(text);
    });
}

/// Aviso que a pessoa pode fechar. Devolve se fechou.
pub(crate) fn banner(ui: &mut Ui, tone: Tone, text: &str) -> bool {
    framed(ui, tone, |ui| {
        beside(
            ui,
            |ui| button(ui, Look::Plain, true, "Fechar"),
            |ui| {
                ui.label(text);
            },
        )
    })
}

fn framed<R>(ui: &mut Ui, tone: Tone, add: impl FnOnce(&mut Ui) -> R) -> R {
    let frame = Frame::new()
        .fill(palette(ui).card)
        .stroke(Stroke::new(1.5, tone.color(ui)))
        .corner_radius(8)
        .inner_margin(10);
    let shown = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui)
    });
    shown.inner
}

/// Uma ação à direita e o texto no espaço que sobra, quebrando linhas se preciso.
pub(crate) fn beside<R>(
    ui: &mut Ui,
    action: impl FnOnce(&mut Ui) -> R,
    text: impl FnOnce(&mut Ui),
) -> R {
    let layout = Layout::right_to_left(Align::Min);
    let row = vec2(ui.available_width(), 0.0);
    let shown = ui.allocate_ui_with_layout(row, layout, |ui| {
        // O alinhamento da linha vale também para o texto dentro de um botão.
        let middle = Layout::right_to_left(Align::Center);
        let result = ui.with_layout(middle, action).inner;
        ui.with_layout(Layout::top_down(Align::Min), text);
        result
    });
    shown.inner
}
