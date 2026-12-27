//! Cores e medidas, iguais nos três sistemas, claras ou escuras conforme o sistema.

use egui::{
    Color32, Context, CornerRadius, FontFamily, FontId, Stroke, Style, TextStyle, Theme, Ui, vec2,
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
    back: Color32::from_rgb(0x14, 0x18, 0x1D),
    card: Color32::from_rgb(0x1E, 0x24, 0x2B),
    raised: Color32::from_rgb(0x2A, 0x32, 0x3B),
    line: Color32::from_rgb(0x33, 0x3D, 0x48),
    edge: Color32::from_rgb(0x6B, 0x7B, 0x8B),
    text: Color32::from_rgb(0xE8, 0xED, 0xF2),
    weak: Color32::from_rgb(0xA3, 0xB0, 0xBD),
    accent: Color32::from_rgb(0x4C, 0xC2, 0xB0),
    on_accent: Color32::from_rgb(0x06, 0x21, 0x1D),
    danger: Color32::from_rgb(0xC9, 0x3A, 0x32),
    on_danger: Color32::WHITE,
    good: Color32::from_rgb(0x6F, 0xD0, 0x8C),
    warning: Color32::from_rgb(0xF0, 0xB8, 0x4A),
};

const LIGHT: Palette = Palette {
    back: Color32::from_rgb(0xF4, 0xF6, 0xF8),
    card: Color32::WHITE,
    raised: Color32::from_rgb(0xE6, 0xEB, 0xF0),
    line: Color32::from_rgb(0xD3, 0xDA, 0xE2),
    edge: Color32::from_rgb(0x7A, 0x88, 0x96),
    text: Color32::from_rgb(0x17, 0x20, 0x2A),
    weak: Color32::from_rgb(0x54, 0x62, 0x70),
    accent: Color32::from_rgb(0x0B, 0x73, 0x66),
    on_accent: Color32::WHITE,
    danger: Color32::from_rgb(0xB9, 0x2B, 0x27),
    on_danger: Color32::WHITE,
    good: Color32::from_rgb(0x1B, 0x7A, 0x3D),
    warning: Color32::from_rgb(0x8A, 0x5A, 0x00),
};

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
    ctx.style_mut_of(Theme::Dark, |style| dress(style, &DARK));
    ctx.style_mut_of(Theme::Light, |style| dress(style, &LIGHT));
}

fn dress(style: &mut Style, colors: &Palette) {
    let proportional = |size| FontId::new(size, FontFamily::Proportional);
    style.text_styles = [
        (TextStyle::Heading, proportional(22.0)),
        (TextStyle::Body, proportional(15.0)),
        (TextStyle::Button, proportional(15.0)),
        (TextStyle::Small, proportional(13.0)),
        (
            TextStyle::Monospace,
            FontId::new(14.0, FontFamily::Monospace),
        ),
    ]
    .into();
    style.spacing.item_spacing = vec2(8.0, 10.0);
    style.spacing.button_padding = vec2(14.0, 7.0);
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
