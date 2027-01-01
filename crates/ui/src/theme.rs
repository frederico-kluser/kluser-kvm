//! Cores e medidas, iguais nos três sistemas, claras ou escuras conforme o sistema.

use std::sync::Arc;

use egui::{
    Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, RichText,
    Stroke, Style, TextStyle, Theme, Ui, vec2,
};

/// Cores com significado.
pub(crate) struct Palette {
    pub back: Color32,
    pub card: Color32,
    /// Botões comuns.
    pub raised: Color32,
    /// Separa blocos.
    pub line: Color32,
    /// Contorno do que se pode clicar ou preencher.
    pub edge: Color32,
    pub text: Color32,
    pub weak: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub danger: Color32,
    pub on_danger: Color32,
    pub good: Color32,
    pub warning: Color32,
}

const DARK: Palette = Palette {
    back: rgb(0x0E1421),
    card: rgb(0x171F30),
    raised: rgb(0x222E44),
    line: rgb(0x303C54),
    edge: rgb(0x70819D),
    text: rgb(0xF1F5FF),
    weak: rgb(0xACBBD4),
    accent: rgb(0x91B4FF),
    on_accent: rgb(0x0B1C41),
    danger: rgb(0xCD3845),
    on_danger: Color32::WHITE,
    good: rgb(0x56DDB3),
    warning: rgb(0xFFCA78),
};

const LIGHT: Palette = Palette {
    back: rgb(0xF4F6FB),
    card: Color32::WHITE,
    raised: rgb(0xE8EEFC),
    line: rgb(0xDCE3EF),
    edge: rgb(0x7B89A4),
    text: rgb(0x111D36),
    weak: rgb(0x536580),
    accent: rgb(0x254FE0),
    on_accent: Color32::WHITE,
    danger: rgb(0xBC263A),
    on_danger: Color32::WHITE,
    good: rgb(0x087351),
    warning: rgb(0x895100),
};

pub(crate) const fn rgb(hex: u32) -> Color32 {
    let [_, r, g, b] = hex.to_be_bytes();
    Color32::from_rgb(r, g, b)
}

/// A fonte variável mantém os mesmos glifos de apoio nos dois pesos.
pub(crate) fn semibold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).size(size).variation("wght", 620.)
}

/// Fundo da tela de quem está controlando: neutro, para não disputar atenção com o outro computador.
pub(crate) const NEUTRAL: Color32 = Color32::from_rgb(0x0E, 0x11, 0x15);
pub(crate) const ON_NEUTRAL: Color32 = DARK.text;
pub(crate) const WEAK_ON_NEUTRAL: Color32 = DARK.weak;

pub(crate) fn palette(ui: &Ui) -> &'static Palette {
    match ui.visuals().dark_mode {
        true => &DARK,
        false => &LIGHT,
    }
}

/// Aplica as cores e medidas a uma janela.
pub fn apply(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "Inter".into(),
        Arc::new(FontData::from_static(include_bytes!("../fonts/Inter.ttf"))),
    );
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "Inter".into());
    ctx.set_fonts(fonts);
    ctx.style_mut_of(Theme::Dark, |style| dress(style, &DARK));
    ctx.style_mut_of(Theme::Light, |style| dress(style, &LIGHT));
}

fn dress(style: &mut Style, colors: &Palette) {
    let proportional = |size| FontId::new(size, FontFamily::Proportional);
    style.text_styles = [
        (TextStyle::Heading, proportional(22.0)),
        (TextStyle::Body, proportional(14.5)),
        (TextStyle::Button, proportional(14.5)),
        (TextStyle::Small, proportional(13.0)),
        (
            TextStyle::Monospace,
            FontId::new(14.0, FontFamily::Monospace),
        ),
    ]
    .into();
    style.spacing.item_spacing = vec2(9.0, 9.0);
    style.spacing.button_padding = vec2(12.0, 7.0);
    // Alvos grandes o bastante para clicar sem mirar.
    style.spacing.interact_size.y = 36.0;
    style.spacing.icon_width = 18.0;
    style.spacing.icon_width_inner = 10.0;
    let visuals = &mut style.visuals;
    visuals.panel_fill = colors.back;
    visuals.window_fill = colors.card;
    visuals.extreme_bg_color = colors.card;
    visuals.override_text_color = Some(colors.text);
    visuals.weak_text_color = Some(colors.weak);
    visuals.hyperlink_color = colors.accent;
    visuals.selection.bg_fill = colors.accent.gamma_multiply(0.35);
    visuals.selection.stroke = Stroke::new(1.5, colors.accent);
    let widgets = &mut visuals.widgets;
    for widget in [
        &mut widgets.noninteractive,
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        widget.corner_radius = CornerRadius::same(8);
        widget.bg_stroke = Stroke::new(1.0, colors.edge);
        widget.bg_fill = colors.card;
        widget.weak_bg_fill = colors.raised;
    }
    widgets.noninteractive.bg_stroke.color = colors.line;
    widgets.inactive.weak_bg_fill = colors.card;
    widgets.hovered.weak_bg_fill = colors.raised;
    widgets.active.weak_bg_fill = colors.raised;
    // O contorno mostra onde o teclado está.
    widgets.hovered.bg_stroke = Stroke::new(1.5, colors.accent);
    widgets.active.bg_stroke = Stroke::new(2.0, colors.accent);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Contraste entre duas cores, como a WCAG define.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let light = |color: Color32| {
            let [r, g, b, _] = egui::Rgba::from(color).to_array();
            0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
        };
        light(a).max(light(b)) / light(a).min(light(b))
    }

    #[test]
    fn contornos_e_avisos_se_destacam_do_fundo() {
        for colors in [&DARK, &LIGHT] {
            let marks = [
                colors.edge,
                colors.accent,
                colors.danger,
                colors.good,
                colors.warning,
            ];
            for back in [colors.back, colors.card] {
                for mark in marks {
                    let found = contrast(mark, back);
                    assert!(found >= 3.0, "{mark:?} sobre {back:?}: {found}");
                }
            }
        }
    }
}
