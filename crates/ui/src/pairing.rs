//! Comparação do número de segurança.

use std::time::Instant;

use egui::{Align, Key, Label, Layout, Rect, RichText, Sense, Stroke, Ui, vec2};
use kkvm_engine::{Command, PairingView};

use crate::parts::{self, Look, Tone, button, card, weak};
use crate::text;
use crate::theme::{palette, semibold};
use crate::{Asks, Screens};

/// Grupos por linha. Doze grupos dão três linhas, fáceis de ler em voz alta.
const ACROSS: usize = 4;

fn comparison(ui: &mut Ui, pairing: &PairingView) {
    let colors = palette(ui);
    let remaining = pairing.until.saturating_duration_since(Instant::now());
    let ink = if remaining.as_secs() < 15 {
        colors.warning
    } else {
        colors.weak
    };
    ui.horizontal(|ui| {
        ui.label(semibold("Número de segurança", 15.));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let time = format!("Restam {}", text::left(pairing.until));
            ui.label(RichText::new(time).small().color(ink));
        });
    });

    // Os mesmos quatro grupos por linha em ambas as telas, inclusive na janela mínima.
    // Cada grupo continua sendo uma etiqueta própria, na ordem de leitura.
    let width = ui.available_width();
    let column = width / ACROSS as f32;
    let size = (column / 4.4).clamp(17., 26.);
    let height = size + 22.;
    ui.spacing_mut().item_spacing.y = 5.;
    for row in pairing.number.chunks(ACROSS) {
        let (line, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        ui.painter().rect_filled(line, 9, colors.back);
        for (i, group) in row.iter().enumerate() {
            let origin = line.left_top() + vec2(i as f32 * column, 0.);
            let cell = Rect::from_min_size(origin, vec2(column, height));
            if i > 0 {
                let middle = cell.left_center();
                let half = vec2(0., size * 0.45);
                ui.painter()
                    .line_segment([middle - half, middle + half], Stroke::new(1., colors.line));
            }
            let digits = RichText::new(group)
                .monospace()
                .size(size)
                .color(colors.text);
            ui.place(cell, Label::new(digits).extend().halign(Align::Center));
        }
    }
}

impl Screens {
    pub(crate) fn pairing(&mut self, ui: &mut Ui, pairing: &PairingView, asks: &mut Asks) {
        let settled = self.is_settled(ui.ctx());
        let name = &pairing.nickname;
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            asks.push(Command::ConfirmPairing(false));
        }
        parts::page(ui, |ui| {
            if pairing.number.is_empty() {
                ui.heading(semibold("Conectando", 22.));
                card(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        crate::motion::spinner(ui);
                        weak(ui, "Procurando o computador na rede local…");
                    });
                    if button(ui, Look::Plain, true, "Cancelar") {
                        asks.push(Command::ConfirmPairing(false));
                    }
                });
                return;
            }
            parts::heading(
                ui,
                &format!("Parear com {name}"),
                "Compare estes números nas duas telas. Basta conferir uma vez, sem digitar nada.",
            );
            ui.add_space(3.);
            card(ui, |ui| comparison(ui, pairing));
            if pairing.name_taken {
                parts::note(
                    ui,
                    Tone::Warning,
                    &format!(
                        "Você já tem outro computador chamado {name}. Confira se este é mesmo um segundo \
                         computador."
                    ),
                );
            }
            if pairing.confirmed_here {
                ui.label(semibold(
                    "Você confirmou. Falta a confirmação no outro computador.",
                    15.,
                ));
                if button(ui, Look::Plain, true, "Cancelar") {
                    asks.push(Command::ConfirmPairing(false));
                }
            } else {
                weak(
                    ui,
                    "Confirme nos dois computadores apenas se todos os números forem iguais.",
                );
                ui.horizontal_wrapped(|ui| {
                    if button(ui, Look::Plain, true, "É diferente") {
                        asks.push(Command::ConfirmPairing(false));
                    }
                    if button(ui, Look::Primary, settled, "É igual") {
                        asks.push(Command::ConfirmPairing(true));
                    }
                });
            }
        });
    }
}
