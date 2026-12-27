//! Ajustes, pares e permissões.

use egui::{ComboBox, RichText, TextEdit, Ui};
use kkvm_engine::{Command, EXIT_KEYS, Snapshot};
use kkvm_ipc::Capability;
use kkvm_platform::Availability;
use kkvm_session::PeerId;

use crate::parts::{self, Look, beside, button, button_for, card, section, weak};
use crate::text;
use crate::{Asks, Screens, home};

impl Screens {
    pub(crate) fn settings(&mut self, ui: &mut Ui, view: &Snapshot, asks: &mut Asks) {
        ui.heading("Ajustes");
        self.nickname(ui, view, asks);
        exit_key(ui, view, asks);
        home::network(ui, view, asks);
        self.peers(ui, view, asks);

        section(ui, "Permissões do sistema");
        match &view.abilities {
            None => weak(ui, "Conferindo…"),
            Some(abilities) => {
                for status in &abilities.list {
                    card(ui, |ui| {
                        ability(ui, status, asks);
                        for limitation in &status.limitations {
                            weak(ui, limitation.describe());
                        }
                    });
                }
            }
        }
        ui.horizontal_wrapped(|ui| {
            if button(ui, Look::Plain, true, "Conferir de novo") {
                asks.push(Command::Diagnose);
            }
            let ready = view.abilities.is_some();
            if button(ui, Look::Plain, ready, "Copiar diagnóstico") {
                ui.ctx().copy_text(crate::report(view));
            }
        });
        weak(ui, "O diagnóstico não inclui nomes, endereços nem chaves.");

        section(ui, "Sobre");
        weak(
            ui,
            format!(
                "Kluser KVM {}. Código aberto, licenças MIT e Apache 2.0.",
                crate::version()
            ),
        );
        weak(ui, format!("Chave deste computador: {}", view.me.short_id));
    }

    fn nickname(&mut self, ui: &mut Ui, view: &Snapshot, asks: &mut Asks) {
        let label = ui.label("Nome deste computador");
        ui.horizontal_wrapped(|ui| {
            let mut name = self.nickname.clone().unwrap_or(view.me.nickname.clone());
            let field = TextEdit::singleline(&mut name)
                .char_limit(40)
                .desired_width(240.0);
            if ui.add(field).labelled_by(label.id).changed() {
                self.nickname = Some(name.clone());
            }
            let changed = !name.trim().is_empty() && name != view.me.nickname;
            if button(ui, Look::Plain, changed, "Salvar nome") {
                asks.push(Command::Rename(name));
                self.nickname = None;
            }
        });
        weak(
            ui,
            "Quem está na mesma rede vê este nome só enquanto este computador está visível.",
        );
    }

    fn peers(&mut self, ui: &mut Ui, view: &Snapshot, asks: &mut Asks) {
        section(ui, "Computadores pareados");
        let mut any = false;
        for computer in &view.computers {
            let Some(peer) = computer.peer else {
                continue;
            };
            any = true;
            let id = computer.short_id.as_deref().unwrap_or_default();
            card(ui, |ui| self.peer(ui, peer, &computer.nickname, id, asks));
        }
        if !any {
            weak(ui, "Nenhum ainda. O pareamento começa na aba Controlar.");
        }
    }

    fn peer(&mut self, ui: &mut Ui, peer: PeerId, name: &str, id: &str, asks: &mut Asks) {
        if self.forgetting == Some(peer) {
            ui.label(format!(
                "Esquecer {name}? Para usar os dois juntos de novo, será preciso parear outra vez."
            ));
            ui.horizontal_wrapped(|ui| {
                if button(ui, Look::Danger, true, "Esquecer este computador") {
                    asks.push(Command::Forget(peer));
                    self.forgetting = None;
                }
                if button(ui, Look::Plain, true, "Manter") {
                    self.forgetting = None;
                }
            });
            return;
        }
        if let Some((_, text)) = self.renaming.as_mut().filter(|(p, _)| *p == peer) {
            let label = ui.label(format!("Novo nome para {name}, só neste computador"));
            let field = TextEdit::singleline(text).char_limit(40);
            ui.add(field).labelled_by(label.id);
            let new = text.trim().to_owned();
            ui.horizontal_wrapped(|ui| {
                if button(ui, Look::Primary, !new.is_empty(), "Salvar") {
                    asks.push(Command::RenamePeer(peer, new));
                    self.renaming = None;
                }
                if button(ui, Look::Plain, true, "Cancelar") {
                    self.renaming = None;
                }
            });
            return;
        }
        beside(
            ui,
            |ui| {
                if button_for(ui, Look::Plain, true, "Esquecer", name) {
                    self.forgetting = Some(peer);
                }
                if button_for(ui, Look::Plain, true, "Renomear", name) {
                    self.renaming = Some((peer, name.to_owned()));
                }
            },
            |ui| {
                ui.label(RichText::new(name).strong());
                weak(ui, id);
            },
        );
    }
}

fn exit_key(ui: &mut Ui, view: &Snapshot, asks: &mut Asks) {
    let label = ui.label("Tecla de saída");
    let shown = ComboBox::from_id_salt("tecla")
        .selected_text(text::key_name(view.me.exit_key))
        .show_ui(ui, |ui| {
            for key in EXIT_KEYS {
                let is_chosen = key == view.me.exit_key;
                let clicked = ui
                    .selectable_label(is_chosen, text::key_name(key))
                    .clicked();
                if clicked && !is_chosen {
                    asks.push(Command::ExitKey(key));
                }
            }
        });
    shown.response.labelled_by(label.id);
    weak(
        ui,
        "Neste teclado, ela encerra na hora: devolve o controle quando você controla, e retira o controle \
         quando alguém usa este computador.",
    );
}

/// Situação de uma função e o que fazer com ela.
pub(crate) fn ability(ui: &mut Ui, status: &Capability, asks: &mut Asks) {
    let can_ask = matches!(
        status.availability,
        Availability::NotRequested | Availability::Denied | Availability::Revoked
    );
    let name = text::function(status.function);
    let asked = beside(
        ui,
        |ui| can_ask && button_for(ui, Look::Plain, true, "Pedir permissão", name),
        |ui| {
            ui.label(RichText::new(name).strong());
            weak(ui, text::availability(status.availability));
        },
    );
    if asked {
        asks.push(Command::Request(status.function));
    }
    if let Some(help) = status.help.as_ref().filter(|_| can_ask) {
        parts::weak(ui, help);
    }
}
