//! A janela local reúne o código, o campo para entrar e os computadores salvos.
use std::time::{Duration, Instant};

use egui::{
    Align, Button, Color32, FontId, Frame, Key, Layout, Margin, Rect, RichText, Sense, Stroke,
    StrokeKind, TextEdit, Ui, vec2,
};
use kkvm_engine::{Command, Snapshot};

use crate::parts::{self, Look, button, button_for, weak};
use crate::theme::palette;
use crate::{Asks, Screens, Tab, code, home};

#[derive(Default)]
pub(crate) struct Local {
    code: String,
    error: Option<&'static str>,
    copied_until: Option<Instant>,
}

fn monitor(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(29., 26.), Sense::hover());
    let line = Stroke::new(2.2, color);
    let display = Rect::from_min_size(rect.min + vec2(1., 2.), vec2(26., 17.));
    let foot = display.center_bottom() + vec2(0., 5.);
    let paint = ui.painter();
    paint.rect_stroke(display, 3, line, StrokeKind::Middle);
    paint.line_segment([display.center_bottom(), foot], line);
    paint.line_segment([foot - vec2(6., 0.), foot + vec2(6., 0.)], line);
}

fn brand(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(34., 34.), Sense::hover());
    let paint = ui.painter();
    paint.rect_filled(rect, 10, palette(ui).accent);
    // Dois elos com sentidos opostos.
    let line = Stroke::new(2.4, palette(ui).on_accent);
    for side in [1., -1.] {
        let a = rect.center() + vec2(8., -4.) * side;
        paint.line_segment([a, a - vec2(16., 0.) * side], line);
        paint.line_segment([a + vec2(0.65, 0.65) * side, a - vec2(4., 4.) * side], line);
    }
    ui.label(RichText::new("Kluser KVM").size(20.).strong());
}

impl Screens {
    pub(crate) fn start_page(&mut self, ui: &mut Ui, view: &Snapshot, asks: &mut Asks) {
        parts::page(ui, |ui| {
            if view.locked {
                ui.disable();
            }
            ui.add_space(6.);
            ui.horizontal(|ui| {
                brand(ui);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(Button::new("Mais opções").frame(false)).clicked() {
                        self.tab = Tab::Control;
                    }
                });
            });
            if self.screen_permission.is_some() {
                self.mac_permissions(ui, view, asks);
            } else {
                ui.add_space(9.);
            }
            self.news(ui, view, asks);
            if view.interface.is_none() {
                home::network(ui, view, asks);
            }
            self.local.my_code(ui, view, asks);
            ui.add_space(10.);
            let ready = self.is_settled(ui.ctx());
            if self.local.connect(ui, view, asks, ready) {
                self.viewing = true;
            }
            ui.add_space(12.);
            ui.separator();
            ui.add_space(6.);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Computadores salvos").size(17.).strong());
                if view.computers.iter().any(|c| c.peer.is_some()) {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(Button::new("Gerenciar").frame(false)).clicked() {
                            self.tab = Tab::Settings;
                        }
                    });
                }
            });
            let mut empty = true;
            for computer in &view.computers {
                let Some(peer) = computer.peer else { continue };
                empty = false;
                let name = &computer.nickname;
                parts::card(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        monitor(ui, palette(ui).weak);
                        ui.label(RichText::new(name).size(16.).strong());
                        if view.computers.iter().any(|other| {
                            other.nickname == *name
                                && other.peer.is_some()
                                && other.peer != Some(peer)
                        }) {
                            weak(ui, computer.short_id.clone().unwrap_or_default());
                        }
                        if let Some((_, grants)) =
                            view.direct_access.iter().find(|(id, _)| *id == peer)
                        {
                            let scope = if !view.trusted_reception {
                                "Acesso pausado"
                            } else if !grants.input {
                                "Pode ver esta tela"
                            } else if grants.video {
                                "Pode ver e controlar"
                            } else {
                                "Pode controlar"
                            };
                            weak(ui, scope);
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        let enabled = ready && view.interface.is_some();
                        if computer.address.is_some() {
                            if button_for(
                                ui,
                                Look::Primary,
                                enabled && view.can_watch,
                                "Ver tela",
                                name,
                            ) {
                                self.viewing = true;
                                asks.push(Command::View { peer, at: None });
                            }
                            if button_for(ui, Look::Plain, enabled, "Controlar", name) {
                                self.viewing = false;
                                asks.push(Command::Connect {
                                    peer,
                                    at: None,
                                    video: true,
                                });
                            }
                        }
                        if view.direct_access.iter().any(|(id, _)| *id == peer)
                            && button_for(ui, Look::Danger, true, "Revogar acesso direto", name)
                        {
                            asks.push(Command::DirectAccess(peer, None));
                        }
                        if computer.address.is_none()
                            && !view.direct_access.iter().any(|(id, _)| *id == peer)
                        {
                            weak(
                                ui,
                                "Digite o código dele para se conectar na outra direção.",
                            );
                        }
                    });
                });
            }
            if empty {
                weak(
                    ui,
                    "Depois da primeira conexão, abra a tela por aqui sem digitar o código de novo.",
                );
            }
        });
    }
}

impl Local {
    fn my_code(&mut self, ui: &mut Ui, view: &Snapshot, asks: &mut Asks) {
        let code = view
            .receiving
            .as_ref()
            .filter(|_| view.code_listening)
            .and_then(|r| r.addresses.iter().find_map(code::format));
        let dark = ui.visuals().dark_mode;
        let fill = if dark {
            Color32::from_rgb(19, 53, 53)
        } else {
            Color32::from_rgb(226, 245, 240)
        };
        let quiet = if dark {
            Color32::from_rgb(178, 219, 211)
        } else {
            Color32::from_rgb(40, 95, 87)
        };
        let ink = if dark {
            Color32::from_rgb(220, 253, 242)
        } else {
            Color32::from_rgb(6, 60, 55)
        };
        let frame = Frame::new()
            .fill(fill)
            .inner_margin(Margin::symmetric(20, 16))
            .corner_radius(16);
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.;
            ui.horizontal(|ui| {
                ui.label(RichText::new("Seu código").color(ink).size(17.).strong());
                if code.is_some() {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new("Rede local").color(quiet).size(14.));
                        let (dot, _) = ui.allocate_exact_size(vec2(8., 8.), Sense::hover());
                        ui.painter()
                            .circle_filled(dot.center(), 4., palette(ui).accent);
                    });
                }
            });
            if let Some(code) = code {
                let size = if code.len() > 12 {
                    23.
                } else if ui.available_width() < 420. {
                    30.
                } else {
                    37.
                };
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&code).monospace().size(size).color(ink));
                    ui.add_space(5.);
                    let copied = self.copied_until.is_some_and(|t| Instant::now() < t);
                    let label = if copied { "Copiado" } else { "Copiar" };
                    if ui
                        .add(
                            Button::new(RichText::new(label).color(ink))
                                .fill(fill)
                                .stroke(Stroke::new(1., quiet)),
                        )
                        .clicked()
                    {
                        ui.ctx().copy_text(code.replace(' ', ""));
                        self.copied_until = Some(Instant::now() + Duration::from_secs(2));
                        ui.ctx().request_repaint_after(Duration::from_secs(2));
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("Compartilhe com quem vai ver sua tela.")
                            .color(quiet)
                            .size(14.),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let label = RichText::new("Pausar").size(14.).color(ink).underline();
                        if ui.add(Button::new(label).frame(false)).clicked() {
                            asks.push(Command::CodeReception(false));
                        }
                    });
                });
            } else if view.code_paused || (view.receiving.is_some() && !view.code_listening) {
                ui.label(RichText::new("Recebimento por código pausado").color(quiet));
                if button(ui, Look::Plain, view.interface.is_some(), "Ativar código") {
                    asks.push(Command::CodeReception(true));
                }
            } else {
                let text = if view.code_listening {
                    "Esta rede não permite um código local. Use Mais opções."
                } else if view.interface.is_none() {
                    "Conecte-se à mesma rede do outro computador."
                } else {
                    "Preparando o código…"
                };
                ui.label(RichText::new(text).color(quiet));
            }
        });
    }

    fn connect(&mut self, ui: &mut Ui, view: &Snapshot, asks: &mut Asks, ready: bool) -> bool {
        ui.label(RichText::new("Acessar outro computador").size(21.).strong());
        let label = ui.label(RichText::new("Código do outro computador").color(palette(ui).weak));
        let mut submitted = false;
        ui.horizontal(|ui| {
            let width = ui.available_width() - 120. - ui.spacing().item_spacing.x;
            let field = TextEdit::singleline(&mut self.code)
                .font(FontId::monospace(19.))
                .hint_text("000 000 000")
                .margin(Margin::symmetric(12, 10))
                .desired_width(width);
            let field = ui.add(field).labelled_by(label.id);
            if field.changed() {
                self.error = None;
            }
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let colors = palette(ui);
            let action = Button::new(
                RichText::new("Conectar")
                    .size(16.)
                    .strong()
                    .color(colors.on_accent),
            )
            .min_size(vec2(120., field.rect.height()))
            .fill(colors.accent)
            .stroke(Stroke::NONE);
            let enabled = ready && view.interface.is_some() && view.can_watch;
            submitted = ui.add_enabled(enabled, action).clicked() || (enabled && enter);
        });
        if submitted {
            if let Some(address) = code::parse(&self.code) {
                if view
                    .receiving
                    .as_ref()
                    .is_some_and(|r| r.addresses.contains(&address))
                {
                    self.error =
                        Some("Este é o seu código. Use o que aparece no outro computador.");
                } else {
                    self.code.clear();
                    self.error = None;
                    asks.push(Command::ConnectCode(address));
                    return true;
                }
            } else {
                self.error =
                    Some("Confira os números e tente de novo. Você pode colar o código inteiro.");
            }
        }
        if let Some(error) = self.error {
            ui.colored_label(palette(ui).danger, error);
        } else if view.video_checked && !view.can_watch {
            weak(
                ui,
                "Este computador está sem vídeo. Use Mais opções para controlar sem imagem.",
            );
        } else {
            weak(ui, "Os dois computadores precisam estar na mesma rede.");
        }
        false
    }
}
