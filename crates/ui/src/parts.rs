//! Peças repetidas nas telas.

use egui::{
    Align, CentralPanel, Color32, CursorIcon, Frame, Label, Layout, Rect, Response, RichText, Role,
    ScrollArea, Sense, Stroke, StrokeKind, TextStyle, TextWrapMode, Ui, UiBuilder, Widget,
    WidgetInfo, WidgetText, pos2, vec2,
};

use crate::theme::{palette, semibold};
use crate::{icons::Icon, motion};

/// Largura do conteúdo. Linhas mais longas cansam a leitura.
const COLUMN: f32 = 652.0;

/// Peso de um botão.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    /// O passo seguinte.
    Primary,
    /// Encerrar.
    Danger,
    Plain,
    Link,
    Glass,
    OnBlue,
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

/// Alvo único para o texto e o pictograma. Apenas a pintura reage ao ponteiro.
pub(crate) struct Action<'a> {
    look: Look,
    label: &'a str,
    icon: Option<Icon>,
    min_size: egui::Vec2,
}

impl<'a> Action<'a> {
    pub(crate) fn new(look: Look, label: &'a str) -> Self {
        Self {
            look,
            label,
            icon: None,
            min_size: vec2(0., 36.),
        }
    }

    pub(crate) fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub(crate) fn size(mut self, width: f32, height: f32) -> Self {
        self.min_size = vec2(width, height);
        self
    }
}

impl Widget for Action<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let colors = palette(ui);
        let large = self.min_size.y >= 42.;
        let pad = if large { 16. } else { 12. };
        let icon_width = if self.icon.is_some() { 24. } else { 0. };
        let size = if large { 15. } else { 13.5 };
        let text = WidgetText::from(semibold(self.label, size));
        let max_text = (ui.available_width() - icon_width - 2. * pad).max(70.);
        let galley = text.into_galley(ui, Some(TextWrapMode::Wrap), max_text, TextStyle::Button);
        let desired = (galley.size() + vec2(icon_width + 2. * pad, 12.)).max(self.min_size);
        let (rect, response) = ui.allocate_exact_size(desired, Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), self.label));
        let response = response.on_hover_cursor(CursorIcon::PointingHand);
        if !ui.is_rect_visible(rect) {
            return response;
        }

        let over = response.hovered() || response.has_focus();
        let hover = ui.ctx().animate_bool_with_time_and_easing(
            response.id.with("sobre"),
            over,
            motion::seconds(ui, 0.16),
            egui::emath::easing::cubic_out,
        );
        let press = ui.ctx().animate_bool_with_time(
            response.id.with("pressionado"),
            response.is_pointer_button_down_on(),
            motion::seconds(ui, 0.08),
        );
        let white = Color32::WHITE;
        let glow = |a| Color32::from_white_alpha(a);
        let shade = |a| Color32::from_rgba_unmultiplied(8, 28, 117, a);
        let (fill, hot, edge, ink) = match self.look {
            Look::Primary => (
                colors.accent,
                colors.accent.lerp_to_gamma(colors.text, 0.2),
                colors.accent,
                colors.on_accent,
            ),
            Look::Danger => (
                colors.danger,
                colors.danger.lerp_to_gamma(Color32::BLACK, 0.17),
                colors.danger,
                colors.on_danger,
            ),
            Look::Plain => (colors.card, colors.raised, colors.line, colors.text),
            Look::Link => (
                Color32::TRANSPARENT,
                colors.raised,
                Color32::TRANSPARENT,
                colors.accent,
            ),
            Look::Glass => (shade(62), shade(123), glow(110), white),
            Look::OnBlue => (Color32::TRANSPARENT, shade(75), Color32::TRANSPARENT, white),
        };
        let face = rect.shrink(press);
        let paint = ui.painter();
        paint.rect_filled(face, 9, fill.lerp_to_gamma(hot, hover));
        let ring = match self.look {
            Look::Glass | Look::OnBlue => white,
            _ => colors.accent,
        };
        let outline = if self.look == Look::Plain {
            edge.lerp_to_gamma(ring, hover)
        } else {
            edge
        };
        paint.rect_stroke(face, 9, Stroke::new(1., outline), StrokeKind::Inside);
        if response.has_focus() {
            paint.rect_stroke(
                rect.expand(2.),
                11,
                Stroke::new(2., ring),
                StrokeKind::Middle,
            );
        }
        let mut pos = face.center() - vec2((galley.size().x + icon_width) / 2., 0.);
        if let Some(icon) = self.icon {
            let x = if icon == Icon::Arrow {
                galley.size().x + 15. + hover * 3.
            } else {
                pos.x += icon_width;
                8. - icon_width
            };
            icon.paint(paint, pos + vec2(x, 0.), if large { 19. } else { 17. }, ink);
        }
        pos.y -= galley.size().y * 0.5;
        paint.galley_with_override_text_color(pos, galley, ink);
        response
    }
}

fn draw(ui: &mut Ui, look: Look, enabled: bool, text: &str) -> Response {
    ui.add_enabled(enabled, Action::new(look, text))
}

pub(crate) fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let colors = palette(ui);
    let frame = Frame::new()
        .fill(colors.card)
        .stroke(Stroke::new(1.0, colors.line))
        .corner_radius(14)
        .shadow(egui::epaint::Shadow {
            offset: [0, 2],
            blur: 8,
            spread: 0,
            color: Color32::from_black_alpha(7),
        })
        .inner_margin(14);
    let shown = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui)
    });
    shown.inner
}

/// Título da tela, com uma frase que diz para que ela serve.
pub(crate) fn heading(ui: &mut Ui, title: &str, purpose: &str) {
    ui.heading(semibold(title, 22.));
    weak(ui, purpose);
}

/// Título de um grupo.
pub(crate) fn section(ui: &mut Ui, title: &str) {
    ui.add_space(8.0);
    ui.label(semibold(title, 16.));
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
