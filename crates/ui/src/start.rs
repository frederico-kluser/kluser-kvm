//! Acesso pelo código da rede local e atalhos dos computadores pareados.

mod art;

use std::time::Duration;

use egui::{
    Align, Color32, FontId, Frame, Key, Layout, Margin, Rect, RichText, Sense, Shape, Stroke,
    StrokeKind, TextEdit, Ui, vec2,
};
use kkvm_engine::{Command, Computer, Snapshot, Standing};

use crate::icons::Icon;
use crate::parts::{self, Action, Look, weak};
use crate::theme::{palette, rgb, semibold};
use crate::{Asks, Screens, Tab, code, home, motion};

#[derive(Default)]
pub(crate) struct Local {
    code: String,
    error: Option<&'static str>,
    copied_until: Option<f64>,
}

fn brand(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(36., 36.), Sense::hover());
    let paint = ui.painter();
    let c = rect.center();
    paint.rect_filled(rect, 11, rgb(0x254FE0));
    let rear = Rect::from_center_size(c - vec2(3., 3.), vec2(17., 12.));
    paint.rect_stroke(rear, 2, Stroke::new(1.8, rgb(0x90D1FF)), StrokeKind::Middle);
    let front = Rect::from_center_size(c + vec2(3., 2.), vec2(18., 13.));
    paint.rect_filled(front.expand(1.5), 3, rgb(0x254FE0));
    paint.rect_filled(front, 2, Color32::WHITE);
    Icon::Cursor.paint(paint, c + vec2(7., 7.), 14., rgb(0x2149C6));
    ui.label(
        semibold("Kluser KVM", 21.)
            .variation("wght", 710.)
            .extra_letter_spacing(-0.65),
    );
}

fn header(ui: &mut Ui, view: &Snapshot, tab: &mut Tab) {
    ui.horizontal(|ui| {
        let wide = ui.available_width() >= 500.;
        brand(ui);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add(Action::new(Look::Plain, "Mais opções").icon(Icon::Options))
                .clicked()
            {
                *tab = Tab::Control;
            }
            if wide && view.interface.is_some() {
                let color = palette(ui).good;
                ui.add_space(6.);
                ui.label(semibold("Rede local", 13.).color(palette(ui).weak));
                let (dot, _) = ui.allocate_exact_size(vec2(10., 14.), Sense::hover());
                ui.painter()
                    .circle_filled(dot.center(), 6.5, color.gamma_multiply(0.13));
                ui.painter().circle_filled(dot.center(), 3.5, color);
            }
        });
    });
}

fn device(ui: &mut Ui, available: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(42., 42.), Sense::hover());
    let colors = palette(ui);
    ui.painter().rect_filled(rect, 12, colors.raised);
    Icon::Monitor.paint(ui.painter(), rect.center(), 23., colors.accent);
    if available {
        ui.painter().circle(
            rect.max - vec2(4., 4.),
            5.,
            colors.good,
            Stroke::new(2., colors.card),
        );
    }
}

impl Screens {
    pub(crate) fn start_page(&mut self, ui: &mut Ui, view: &Snapshot, asks: &mut Asks) {
        parts::page(ui, |ui| {
            if view.locked {
                ui.disable();
            }
            ui.add_space(6.);
            header(ui, view, &mut self.tab);
            ui.add_space(9.);
            self.news(ui, view, asks);
            if view.interface.is_none() {
                home::network(ui, view, asks);
            }
            self.local.my_code(ui, view, asks);
            if self.screen_permission.is_some() {
                self.mac_permissions(ui, view, asks);
            }
            ui.add_space(7.);
            let ready = self.is_settled(ui.ctx());
            let connected = parts::card(ui, |ui| self.local.connect(ui, view, asks, ready));
            if connected {
                self.viewing = true;
            }
            ui.add_space(6.);
            let mut peers = view
                .computers
                .iter()
                .filter(|c| c.peer.is_some())
                .peekable();
            let empty = peers.peek().is_none();
            ui.horizontal(|ui| {
                ui.label(semibold("Computadores salvos", 17.5));
                if !empty {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(Action::new(Look::Link, "Gerenciar").size(0., 32.))
                            .clicked()
                        {
                            self.tab = Tab::Settings;
                        }
                    });
                }
            });
            if empty {
                parts::card(ui, |ui| {
                    ui.horizontal(|ui| {
                        device(ui, false);
                        ui.add_space(4.);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 3.;
                            ui.label(semibold("Nenhum computador salvo", 14.5));
                            weak(ui, "A primeira conexão cria um atalho aqui.");
                        });
                    });
                });
            }
            for computer in peers {
                parts::card(ui, |ui| self.saved(ui, view, computer, asks, ready));
            }
        });
    }

    fn saved(
        &mut self,
        ui: &mut Ui,
        view: &Snapshot,
        computer: &Computer,
        asks: &mut Asks,
        ready: bool,
    ) {
        let Some(peer) = computer.peer else { return };
        let name = &computer.nickname;
        let grant = view.direct_access.iter().find(|(id, _)| *id == peer);
        let show_name = |ui: &mut Ui| {
            ui.horizontal(|ui| {
                let available = matches!(computer.standing, Standing::Available);
                device(ui, available);
                ui.add_space(3.);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.;
                    ui.label(semibold(name, 15.));
                    if view.computers.iter().any(|other| {
                        other.nickname == *name && other.peer.is_some() && other.peer != Some(peer)
                    }) {
                        weak(ui, computer.short_id.clone().unwrap_or_default());
                    }
                    let scope = match grant {
                        Some(_) if !view.trusted_reception => "Acesso pausado",
                        Some((_, g)) if !g.input => "Pode ver esta tela",
                        Some((_, g)) if g.video => "Pode ver e controlar",
                        Some(_) => "Pode controlar",
                        None if computer.address.is_none() => {
                            "Digite o código dele para se conectar na outra direção."
                        }
                        None if available => "Disponível na rede",
                        None => "Pareado",
                    };
                    ui.label(RichText::new(scope).size(13.).color(palette(ui).weak));
                });
            });
        };
        let mut actions = |ui: &mut Ui| {
            let enabled = ready && view.interface.is_some();
            let watch = Action::new(Look::Primary, "Ver tela")
                .icon(Icon::Eye)
                .size(108., 36.);
            if ui
                .add_enabled(enabled && view.can_watch, watch)
                .accessible_name(format!("Ver tela: {name}"))
                .clicked()
            {
                self.viewing = true;
                asks.push(Command::View { peer, at: None });
            }
            let control = Action::new(Look::Plain, "Controlar")
                .icon(Icon::Cursor)
                .size(117., 36.);
            if ui
                .add_enabled(enabled, control)
                .accessible_name(format!("Controlar: {name}"))
                .clicked()
            {
                self.viewing = false;
                asks.push(Command::Connect {
                    peer,
                    at: None,
                    video: true,
                });
            }
        };
        if computer.address.is_none() {
            show_name(ui);
        } else if ui.available_width() < 490. {
            show_name(ui);
            ui.horizontal(&mut actions);
        } else {
            ui.horizontal(|ui| {
                let name_space = ui.available_width() - 225. - 2. * ui.spacing().item_spacing.x;
                ui.allocate_ui_with_layout(
                    vec2(name_space, 42.),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(name_space);
                        show_name(ui);
                    },
                );
                actions(ui);
            });
        }
        if grant.is_some()
            && parts::button_for(ui, Look::Danger, true, "Revogar acesso direto", name)
        {
            asks.push(Command::DirectAccess(peer, None));
        }
    }
}

impl Local {
    fn my_code(&mut self, ui: &mut Ui, view: &Snapshot, asks: &mut Asks) {
        let code = view
            .receiving
            .as_ref()
            .filter(|_| view.code_listening)
            .and_then(|r| r.addresses.iter().find_map(code::format));
        let wide = ui.available_width() >= 600.;
        let inset = if wide { 22 } else { 16 };
        let frame = Frame::new()
            .fill(art::BASE)
            .inner_margin(Margin::symmetric(inset, 15))
            .corner_radius(18);
        let response = frame.show(ui, |ui| {
            let background = ui.painter().add(Shape::Noop);
            ui.set_width(ui.available_width());
            ui.set_min_height(118.);
            if wide {
                ui.set_max_width(ui.available_width() - 195.);
            }
            ui.spacing_mut().item_spacing.y = 4.;
            ui.label(semibold("Seu código", 15.).color(rgb(0xE6EEFF)));
            if let Some(code) = &code {
                let size = match (code.len() > 12, wide) {
                    (true, true) => 23.,
                    (true, false) => 18.,
                    (false, true) => 39.,
                    (false, false) => 29.,
                };
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = if wide { 16. } else { 8. };
                    ui.label(
                        semibold(code, size)
                            .variation("wght", 670.)
                            .color(Color32::WHITE),
                    );
                    let copied = self
                        .copied_until
                        .is_some_and(|until| ui.input(|i| i.time) < until);
                    let (label, icon) = if copied {
                        ("Copiado", Icon::Check)
                    } else {
                        ("Copiar", Icon::Copy)
                    };
                    if ui
                        .add(Action::new(Look::Glass, label).size(107., 36.).icon(icon))
                        .clicked()
                    {
                        ui.ctx().copy_text(code.replace(' ', ""));
                        let duration = Duration::from_secs(2);
                        self.copied_until = Some(ui.input(|i| i.time) + duration.as_secs_f64());
                        ui.ctx().request_repaint_after(duration);
                    }
                });
                ui.add_space(2.);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.;
                    let ink = rgb(0xDFEBFF);
                    let (mark, _) = ui.allocate_exact_size(vec2(17., 17.), Sense::hover());
                    Icon::Shield.paint(ui.painter(), mark.center(), 17., ink);
                    let help = if wide {
                        "Compartilhe só com quem você confia."
                    } else {
                        "Compartilhe com cuidado."
                    };
                    ui.label(RichText::new(help).size(13.).color(ink));
                    if ui
                        .add(
                            Action::new(Look::OnBlue, "Pausar")
                                .size(0., 32.)
                                .icon(Icon::Pause),
                        )
                        .clicked()
                    {
                        asks.push(Command::CodeReception(false));
                    }
                });
            } else {
                ui.add_space(5.);
                let paused = view.code_paused || (view.receiving.is_some() && !view.code_listening);
                let text = if paused {
                    "Recebimento por código pausado"
                } else if view.code_listening {
                    "Esta rede não permite um código local. Use Mais opções."
                } else if view.interface.is_none() {
                    "Conecte-se à mesma rede do outro computador."
                } else {
                    "Preparando o código…"
                };
                ui.label(semibold(text, if wide { 17. } else { 15. }).color(Color32::WHITE));
                if paused
                    && ui
                        .add_enabled(
                            view.interface.is_some(),
                            Action::new(Look::Glass, "Ativar código"),
                        )
                        .clicked()
                {
                    asks.push(Command::CodeReception(true));
                }
            }
            background
        });
        let copied = self
            .copied_until
            .is_some_and(|until| ui.input(|i| i.time) < until);
        ui.painter().set(
            response.inner,
            art::banner(ui, response.response.rect, wide, code.is_some(), copied),
        );
    }

    fn connect(&mut self, ui: &mut Ui, view: &Snapshot, asks: &mut Asks, ready: bool) -> bool {
        ui.label(semibold("Acessar outro computador", 18.));
        ui.add_space(3.);
        let submitted = ui
            .horizontal(|ui| {
                let colors = palette(ui);
                let narrow = ui.available_width() < 472.;
                let button_width = if narrow { 130. } else { 150. };
                let width = ui.available_width() - button_width - ui.spacing().item_spacing.x;
                let id = ui.make_persistent_id("código do destino");
                let focused = ui.memory(|m| m.has_focus(id));
                let k = ui.ctx().animate_bool_with_time(
                    id.with("foco"),
                    focused,
                    motion::seconds(ui, 0.18),
                );
                let border = if self.error.is_some() {
                    colors.danger
                } else {
                    colors.edge.lerp_to_gamma(colors.accent, k)
                };
                let frame = Frame::new()
                    .fill(colors.back)
                    .inner_margin(Margin {
                        left: 41,
                        right: 10,
                        top: 10,
                        bottom: 10,
                    })
                    .stroke(Stroke::new(1., border))
                    .corner_radius(10);
                let input = TextEdit::singleline(&mut self.code)
                    .id(id)
                    .frame(frame)
                    .font(FontId::proportional(16.))
                    .align(egui::Align2::LEFT_CENTER)
                    .hint_text(
                        RichText::new(if narrow {
                            "000 000 000"
                        } else {
                            "Código do outro computador"
                        })
                        .size(14.5)
                        .color(colors.weak),
                    )
                    .desired_width(width)
                    .min_size(vec2(0., 44.));
                let field = ui.add(input).accessible_name("Código do outro computador");
                Icon::Keyboard.paint(
                    ui.painter(),
                    field.rect.left_center() + vec2(21., 0.),
                    20.,
                    colors.weak.lerp_to_gamma(colors.accent, k),
                );
                if k > 0. {
                    ui.painter().rect_stroke(
                        field.rect.expand(2.),
                        12,
                        Stroke::new(2., colors.accent.gamma_multiply(k * 0.5)),
                        StrokeKind::Middle,
                    );
                }
                if field.changed() {
                    self.error = None;
                }
                let enabled = ready && view.interface.is_some() && view.can_watch;
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                let button = Action::new(Look::Primary, "Conectar")
                    .size(button_width, field.rect.height())
                    .icon(Icon::Arrow);
                ui.add_enabled(enabled, button).clicked() || (enabled && enter)
            })
            .inner;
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
