//! Comparação do número de segurança.

use egui::{Grid, Key, RichText, Ui};
use kkvm_engine::{Command, PairingView};

use crate::parts::{self, Look, Tone, button, card, weak};
use crate::text;
use crate::{Asks, Screens};

/// Grupos por linha. Doze grupos dão três linhas, fáceis de ler em voz alta.
const ACROSS: usize = 4;

impl Screens {
    pub(crate) fn pairing(&mut self, ui: &mut Ui, pairing: &PairingView, asks: &mut Asks) {
        let settled = self.is_settled(ui.ctx());
        let name = &pairing.nickname;
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            asks.push(Command::ConfirmPairing(false));
        }
        parts::page(ui, |ui| {
            if pairing.number.is_empty() {
                parts::heading(ui, "Conectando", "Procurando o computador na rede local…");
                ui.spinner();
                if button(ui, Look::Plain, true, "Cancelar") {
                    asks.push(Command::ConfirmPairing(false));
                }
                return;
            }
            parts::heading(
                ui,
                &format!("Parear com {name}"),
                "Compare estes números nas duas telas. Basta conferir uma vez, sem digitar nada.",
            );
            card(ui, |ui| {
                let wide = ui.available_width() >= 460.;
                let size = if wide { 24. } else { 19. };
                let spacing = if wide { 26. } else { 16. };
                Grid::new("número").spacing([spacing, 10.0]).show(ui, |ui| {
                    for (n, group) in pairing.number.iter().enumerate() {
                        ui.label(RichText::new(group).monospace().size(size));
                        if (n + 1) % ACROSS == 0 {
                            ui.end_row();
                        }
                    }
                });
            });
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
                ui.label("Você confirmou. Falta a confirmação no outro computador.");
                if button(ui, Look::Plain, true, "Cancelar") {
                    asks.push(Command::ConfirmPairing(false));
                }
            } else {
                ui.horizontal_wrapped(|ui| {
                    if button(ui, Look::Plain, true, "É diferente") {
                        asks.push(Command::ConfirmPairing(false));
                    }
                    if button(ui, Look::Primary, settled, "É igual") {
                        asks.push(Command::ConfirmPairing(true));
                    }
                });
                weak(
                    ui,
                    "Confirme nos dois computadores apenas se todos os números forem iguais.",
                );
            }
            weak(ui, format!("Restam {}", text::left(pairing.until)));
        });
    }
}
