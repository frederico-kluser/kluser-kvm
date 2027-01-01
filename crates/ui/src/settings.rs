//! Ajustes, pares e permissões.

use egui::{Button, Color32, ComboBox, RichText, Sense, TextEdit, Ui, vec2};
use kkvm_engine::{Command, EXIT_KEYS, Snapshot};
use kkvm_ipc::Capability;
use kkvm_platform::{Availability, Function};
use kkvm_session::{Grants, PeerId};

use crate::parts::{self, Look, beside, button, button_for, card, section, weak};
use crate::text;
use crate::theme::{palette, semibold};
use crate::{Asks, Screens, Tab, home};

fn input_status(input: Option<Availability>) -> &'static str {
    match input {
        Some(Availability::Granted) => "permitidos",
        Some(Availability::Unverified) => "não verificados",
        Some(Availability::NotRequested) => "pendentes",
        Some(Availability::Denied) => "negados",
        Some(Availability::Revoked) => "permissão retirada",
        Some(Availability::Unavailable(_)) => "indisponíveis",
        None => "conferindo…",
    }
}

fn indicator(ui: &mut Ui, label: &str, color: Color32) {
    let (dot, _) = ui.allocate_exact_size(vec2(12., 14.), Sense::hover());
    ui.painter()
        .circle_filled(dot.center(), 6., color.gamma_multiply(0.13));
    ui.painter().circle_filled(dot.center(), 3.25, color);
    ui.label(RichText::new(label).small().color(palette(ui).text));
}

impl Screens {
    pub(crate) fn mac_permissions(&self, ui: &mut Ui, view: &Snapshot, asks: &mut Asks) {
        let Some(granted) = self.screen_permission else {
            return;
        };
        let input = view.abilities.as_ref().and_then(|abilities| {
            abilities
                .list
                .iter()
                .find(|cap| cap.function == Function::Receive)
                .map(|cap| cap.availability)
        });
        let colors = palette(ui);
        let screen = if granted {
            ("Gravação de tela · permitida", colors.good)
        } else {
            ("Gravação de tela · pendente", colors.warning)
        };
        let color = match input {
            Some(Availability::Granted) => colors.good,
            Some(Availability::Denied | Availability::Revoked) => colors.danger,
            Some(_) => colors.warning,
            None => colors.weak,
        };
        let input = format!("Teclado e mouse · {}", input_status(input));
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = 23.;
            ui.spacing_mut().item_spacing = vec2(6., 1.);
            ui.spacing_mut().button_padding = vec2(7., 4.);
            beside(
                ui,
                |ui| {
                    if self.tab == Tab::Start {
                        let refresh = semibold("Atualizar", 13.).color(colors.accent);
                        if ui
                            .add(Button::new(refresh).frame_when_inactive(false))
                            .clicked()
                        {
                            asks.push(Command::Diagnose);
                        }
                    }
                },
                |ui| {
                    if ui.available_width() < 480. {
                        ui.horizontal(|ui| indicator(ui, screen.0, screen.1));
                        ui.horizontal(|ui| indicator(ui, &input, color));
                    } else {
                        ui.horizontal(|ui| {
                            indicator(ui, screen.0, screen.1);
                            ui.add_space(12.);
                            indicator(ui, &input, color);
                        });
                    }
                },
            );
        });
    }

    pub(crate) fn settings(&mut self, ui: &mut Ui, view: &Snapshot, asks: &mut Asks) {
        ui.heading(semibold("Ajustes", 22.));
        card(ui, |ui| {
            self.nickname(ui, view, asks);
            ui.separator();
            exit_key(ui, view, asks);
            ui.separator();
            home::network(ui, view, asks);
        });
        card(ui, |ui| {
            beside(ui, crate::motion::toggle, |ui| {
                ui.label(semibold("Aparência", 15.));
            });
        });
        self.peers(ui, view, asks);

        section(ui, "Permissões do sistema");
        self.mac_permissions(ui, view, asks);
        if self.screen_permission.is_some()
            && view.abilities.as_ref().is_some_and(|abilities| {
                abilities.list.iter().any(|cap| {
                    cap.function == Function::Receive
                        && matches!(
                            cap.availability,
                            Availability::Denied | Availability::Revoked
                        )
                })
            })
        {
            weak(
                ui,
                "Já ativou o acesso antes de atualizar o app? Confira se o Mac autorizou a versão instalada. Depois clique em Conferir de novo.",
            );
        }
        if self.screen_permission == Some(false) {
            weak(
                ui,
                "Para permitir a imagem sem nova escolha do monitor, ative o Kluser KVM em \
                 Ajustes do Sistema > Privacidade e Segurança > Gravação de Tela e Áudio do \
                 Sistema. Se o Mac pedir, reabra o aplicativo.",
            );
        }
        match &view.abilities {
            None => weak(ui, "Conferindo…"),
            Some(abilities) => {
                for status in &abilities.list {
                    card(ui, |ui| {
                        if self.screen_permission.is_some()
                            && status.function == Function::ShareScreen
                        {
                            ui.label(semibold("Seletor de monitor do macOS", 15.));
                            let state = match status.availability {
                                Availability::Granted => {
                                    "Pronto para escolher um monitor a cada sessão. A permissão \
                                     de gravação de tela é separada."
                                }
                                other => text::availability(other),
                            };
                            weak(ui, state);
                        } else {
                            ability(ui, status, asks);
                        }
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
        let label = ui.label(semibold("Nome deste computador", 15.));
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

    pub(crate) fn peers(&mut self, ui: &mut Ui, view: &Snapshot, asks: &mut Asks) {
        section(ui, "Computadores pareados");
        let mut any = false;
        for computer in &view.computers {
            let Some(peer) = computer.peer else {
                continue;
            };
            any = true;
            let id = computer.short_id.as_deref().unwrap_or_default();
            card(ui, |ui| {
                self.peer(ui, peer, &computer.nickname, id, asks);
                if !view.me.ephemeral
                    && self.forgetting != Some(peer)
                    && !self.renaming.as_ref().is_some_and(|(p, _)| *p == peer)
                {
                    self.access(ui, view, peer, &computer.nickname, asks);
                }
            });
        }
        if !any {
            weak(ui, "Nenhum ainda. O pareamento começa na aba Controlar.");
        }
    }

    fn access(&mut self, ui: &mut Ui, view: &Snapshot, peer: PeerId, name: &str, asks: &mut Asks) {
        let ready = self.is_settled(ui.ctx()) && view.interface.is_some();
        if view.pending_display == Some(peer) {
            weak(ui, "Conferindo a permissão de imagem do monitor principal…");
            if button(ui, Look::Plain, true, "Cancelar autorização") {
                asks.push(Command::DirectAccess(peer, None));
            }
            return;
        }
        if let Some((_, grants)) = view.direct_access.iter().find(|(id, _)| *id == peer) {
            let scope = if !grants.input {
                "Somente a imagem do monitor principal"
            } else if grants.video {
                "Teclado, mouse e imagem do monitor principal"
            } else {
                "Teclado e mouse"
            };
            let state = if view.trusted_reception {
                "Acesso direto"
            } else {
                "Acesso direto pausado"
            };
            weak(ui, format!("{state} · {scope}"));
            if button_for(ui, Look::Danger, true, "Revogar acesso direto", name) {
                asks.push(Command::DirectAccess(peer, None));
            }
            return;
        }
        if let Some((_, video)) = self.authorizing.as_mut().filter(|(id, _)| *id == peer) {
            ui.label(format!(
                "Permitir que {name} use o teclado e o mouse sem nova confirmação na rede local?"
            ));
            weak(
                ui,
                "A autorização fica salva enquanto você quiser. A conexão funciona na rede escolhida com o aplicativo aberto.",
            );
            if view.can_save_display && view.can_show {
                ui.checkbox(video, "Incluir a imagem do monitor principal");
            }
            let video = *video && view.can_save_display && view.can_show;
            ui.horizontal_wrapped(|ui| {
                if button(ui, Look::Primary, ready, "Autorizar acesso direto") {
                    asks.push(Command::DirectAccess(
                        peer,
                        Some(Grants { input: true, video }),
                    ));
                    self.authorizing = None;
                }
                if button(ui, Look::Plain, true, "Cancelar") {
                    self.authorizing = None;
                }
            });
        } else if button_for(ui, Look::Plain, ready, "Configurar acesso direto", name) {
            self.authorizing = Some((peer, false));
            self.calm = Some(std::time::Instant::now() + crate::SETTLE);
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
                ui.label(semibold(name, 16.));
                weak(ui, id);
            },
        );
    }
}

fn exit_key(ui: &mut Ui, view: &Snapshot, asks: &mut Asks) {
    let label = ui.label(semibold("Tecla de saída", 15.));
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
        "Pressione esta tecla aqui para encerrar o controle em qualquer direção.",
    );
}

/// Situação de uma função e o que fazer com ela.
pub(crate) fn ability(ui: &mut Ui, status: &Capability, asks: &mut Asks) {
    let can_ask = status.availability.can_request();
    let name = text::function(status.function);
    let asked = beside(
        ui,
        |ui| can_ask && button_for(ui, Look::Plain, true, "Pedir permissão", name),
        |ui| {
            ui.label(semibold(name, 15.));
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
