//! As abas, enquanto não há sessão.

use egui::{
    Atom, Button, Color32, ComboBox, Frame, Margin, Panel, Pos2, Rect, RichText, Shape, Stroke,
    TextEdit, Ui, vec2,
};
use kkvm_engine::{Command, Computer, Notice, Receiving, Snapshot, Standing};
use kkvm_lan_signaling::PORT;
use kkvm_platform::{Availability, Function};

use crate::parts::{self, Look, Tone, beside, button, button_for, card, weak};
use crate::text;
use crate::theme::{palette, semibold};
use crate::{Asks, Screens, Tab};

const TABS: [(Tab, &str); 5] = [
    (Tab::Start, "Início"),
    (Tab::Control, "Controlar"),
    (Tab::Receive, "Receber"),
    (Tab::Settings, "Ajustes"),
    (Tab::Internet, "Internet"),
];

fn icon(ui: &Ui, tab: Tab, center: Pos2, color: Color32) {
    let paint = ui.painter();
    let pen = Stroke::new(1.5, color);
    let p = |x, y| center + vec2(x, y);
    match tab {
        Tab::Start => {
            paint.add(Shape::closed_line(
                vec![p(-6., -1.), p(0., -7.), p(6., -1.), p(6., 6.), p(-6., 6.)],
                pen,
            ));
            paint.line_segment([p(0., 6.), p(0., 1.)], pen);
        }
        Tab::Control => {
            paint.add(Shape::closed_line(
                vec![p(-6., -7.), p(7., -1.), p(1., 1.), p(-1., 7.)],
                pen,
            ));
            paint.line_segment([p(1., 1.), p(6., 6.)], pen);
        }
        Tab::Receive => {
            paint.line_segment([p(0., -7.), p(0., 2.)], pen);
            paint.add(Shape::line(vec![p(-4., -2.), p(0., 2.), p(4., -2.)], pen));
            paint.add(Shape::line(
                vec![p(-6., 2.), p(-6., 6.), p(6., 6.), p(6., 2.)],
                pen,
            ));
        }
        Tab::Settings => {
            for (x, y) in [(-2., -5.), (3., 0.), (-2., 5.)] {
                paint.line_segment([p(-7., y), p(7., y)], pen);
                paint.circle_filled(p(x, y), 2., color);
            }
        }
        Tab::Internet => {
            paint.circle_stroke(center, 7., pen);
            paint.add(Shape::ellipse_stroke(center, vec2(3., 7.), pen));
            paint.line_segment([p(-7., 0.), p(7., 0.)], pen);
        }
    }
}

fn navigation(ui: &mut Ui, current: &mut Tab, online: bool) {
    let colors = palette(ui);
    let frame = Frame::new()
        .fill(colors.card)
        .inner_margin(Margin::symmetric(10, 8));
    Panel::top("abas").frame(frame).show(ui, |ui| {
        ui.horizontal(|ui| {
            let available = ui.available_width();
            let width = available.min(624.);
            let gap = 4.;
            let slot = ((width + gap) / TABS.len() as f32).floor() - gap;
            let compact = slot < 104.;
            ui.spacing_mut().item_spacing.x = gap;
            ui.spacing_mut().button_padding = vec2(3., 6.);
            ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::NONE;
            ui.add_space((available - width) * 0.5);
            for (tab, name) in TABS {
                if online && tab != Tab::Internet {
                    continue;
                }
                let selected = *current == tab;
                let progress = ui.ctx().animate_bool_with_time(
                    ui.make_persistent_id(name),
                    selected,
                    crate::motion::seconds(ui, 0.16),
                );
                let ink = if selected {
                    colors.text.lerp_to_gamma(colors.accent, 0.75)
                } else {
                    colors.weak
                };
                let label = semibold(name, if compact { 13. } else { 14. }).color(ink);
                let button = if compact {
                    Button::new(label)
                } else {
                    let symbol = Atom::paint([17., 17.], move |ui, args| {
                        icon(ui, tab, args.rect.center(), ink);
                    });
                    Button::new((symbol, label)).gap(7.)
                };
                let response = ui.add(
                    button
                        .selected(selected)
                        .min_size(vec2(slot, 38.))
                        .corner_radius(9)
                        .fill(colors.card.lerp_to_gamma(colors.accent, 0.09 * progress)),
                );
                if progress > 0. {
                    let center = response.rect.center_bottom() + vec2(0., 4.);
                    let bar = Rect::from_center_size(center, vec2(slot * 0.55 * progress, 3.));
                    ui.painter().rect_filled(bar, 2, colors.accent);
                }
                if response.clicked() {
                    *current = tab;
                }
            }
        });
    });
}

impl Screens {
    pub(crate) fn home(&mut self, ui: &mut Ui, view: &Snapshot, asks: &mut Asks) {
        if view.online.is_some() {
            self.tab = Tab::Internet;
        }
        if self.tab == Tab::Start {
            return self.start_page(ui, view, asks);
        }
        navigation(ui, &mut self.tab, view.online.is_some());
        if self.tab == Tab::Start {
            // Refaça o layout sem as abas antes de exibir o Início.
            ui.ctx().request_discard("voltar ao início");
            return;
        }
        parts::page(ui, |ui| {
            self.news(ui, view, asks);
            if view.locked {
                ui.disable();
            }
            match self.tab {
                Tab::Start => (),
                Tab::Control => self.control(ui, view, asks),
                Tab::Receive => self.receive(ui, view, asks),
                Tab::Internet => self.internet(ui, view, asks),
                Tab::Settings => self.settings(ui, view, asks),
            }
        });
    }

    fn control(&mut self, ui: &mut Ui, view: &Snapshot, asks: &mut Asks) {
        parts::heading(
            ui,
            "Controlar outro computador",
            "O teclado e o mouse daqui passam a agir nele, até você apertar a tecla de saída.",
        );
        network(ui, view, asks);
        permission(ui, view, Function::Control, asks);

        ui.horizontal_wrapped(|ui| {
            let connected = view.interface.is_some();
            let (look, text) = match view.searching {
                true => (Look::Plain, "Parar de procurar"),
                false => (Look::Primary, "Procurar na rede"),
            };
            if button(ui, look, connected, text) {
                asks.push(Command::Search(!view.searching));
            }
            if view.searching {
                weak(ui, "Procurando…");
            }
        });
        self.typed_address(ui, asks);
        if view.can_watch {
            ui.checkbox(&mut self.want_video, "Pedir também a imagem da tela");
        }

        for computer in &view.computers {
            card(ui, |ui| self.computer(ui, computer, view.can_watch, asks));
        }
        if view.computers.is_empty() {
            weak(
                ui,
                "Nenhum computador por aqui ainda. No outro, abra o Kluser KVM, entre em Receber e \
                 aperte “Ficar visível por 2 minutos”.",
            );
        }
    }

    fn typed_address(&mut self, ui: &mut Ui, asks: &mut Asks) {
        let label = ui.label("Ou digite o endereço que aparece no outro computador");
        ui.horizontal_wrapped(|ui| {
            let field = TextEdit::singleline(&mut self.address)
                .hint_text("192.168.0.10")
                .desired_width(200.0);
            let field = ui.add(field).labelled_by(label.id);
            if field.changed() {
                self.address_is_bad = false;
            }
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let typed = !self.address.trim().is_empty();
            if button(ui, Look::Plain, typed, "Procurar endereço") || (entered && typed) {
                match text::parse_address(&self.address) {
                    Some(address) => asks.push(Command::Look(address)),
                    None => self.address_is_bad = true,
                }
            }
        });
        if self.address_is_bad {
            parts::note(
                ui,
                Tone::Warning,
                "Isso não é um endereço. Copie os números que aparecem em Receber, no outro computador.",
            );
        }
    }

    fn computer(&mut self, ui: &mut Ui, computer: &Computer, can_watch: bool, asks: &mut Asks) {
        let settled = self.is_settled(ui.ctx());
        let silent;
        let (status, action) = match (&computer.standing, computer.peer, computer.address) {
            (Standing::Available, Some(peer), _) => ("Pronto para receber", Some((peer, true))),
            (Standing::Known, Some(peer), Some(_)) => ("Fora de vista", Some((peer, false))),
            (Standing::Available | Standing::Known, ..) => ("Fora de vista", None),
            (Standing::Checking, ..) => ("Conferindo quem é…", None),
            (Standing::Stranger(true), ..) => ("Ainda não pareado", None),
            (Standing::Stranger(false), ..) => (
                "Ainda não pareado. No outro computador, marque “Aceitar um computador novo”.",
                None,
            ),
            (Standing::Incompatible, ..) => (
                "Usa outra versão do Kluser KVM. Atualize os dois computadores.",
                None,
            ),
            (Standing::Silent(error), ..) => {
                silent = error.to_string();
                (silent.as_str(), None)
            }
        };
        let text = |ui: &mut Ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(semibold(&computer.nickname, 16.));
                if let Some(id) = &computer.short_id {
                    weak(ui, id);
                }
            });
            weak(ui, status);
        };
        beside(
            ui,
            |ui| {
                if let Some((peer, ready)) = action {
                    if can_watch
                        && button_for(ui, Look::Plain, settled, "Ver tela", &computer.nickname)
                    {
                        self.viewing = true;
                        asks.push(Command::View { peer, at: None });
                    }
                    let look = if ready { Look::Primary } else { Look::Plain };
                    let label = if ready { "Controlar" } else { "Tentar" };
                    if button_for(ui, look, settled, label, &computer.nickname) {
                        self.viewing = false;
                        asks.push(Command::Connect {
                            peer,
                            at: None,
                            video: self.want_video,
                        });
                    }
                }
                if let (Standing::Stranger(true), Some(address)) =
                    (&computer.standing, computer.address)
                    && button_for(ui, Look::Primary, settled, "Parear", &computer.nickname)
                {
                    asks.push(Command::Pair(address));
                }
            },
            text,
        );
    }

    fn receive(&mut self, ui: &mut Ui, view: &Snapshot, asks: &mut Asks) {
        parts::heading(
            ui,
            "Receber o controle",
            "Quem você permitir usa o teclado e o mouse neste computador, até um dos dois encerrar.",
        );
        network(ui, view, asks);
        permission(ui, view, Function::Receive, asks);
        let known = view.computers.iter().any(|c| c.peer.is_some());
        let ready = view.interface.is_some() && self.is_settled(ui.ctx());
        if known && !view.me.ephemeral {
            let mut enabled = view.trusted_reception;
            if ui
                .checkbox(
                    &mut enabled,
                    "Ficar disponível para pares enquanto o aplicativo estiver aberto",
                )
                .changed()
            {
                asks.push(Command::TrustedReception(enabled));
            }
            weak(
                ui,
                "Só os computadores que você autorizou podem entrar sem nova confirmação.",
            );
            self.peers(ui, view, asks);
        }
        if let Some(receiving) = &view.receiving {
            card(ui, |ui| visible(ui, view, receiving, asks));
            if view.code_listening
                && button(ui, Look::Plain, ready, "Anunciar na rede por 2 minutos")
            {
                asks.push(Command::Receive { pairing: true });
            }
            if view.trusted_reception
                && !receiving.pairing
                && button(
                    ui,
                    Look::Plain,
                    ready,
                    "Parear outro computador por 2 minutos",
                )
            {
                asks.push(Command::Receive { pairing: true });
            }
            return;
        }
        if view.trusted_reception {
            weak(
                ui,
                "Aguardando a rede escolhida para voltar a receber convites.",
            );
            return;
        }
        if known {
            ui.checkbox(&mut self.newcomers, "Aceitar um computador novo");
        } else {
            weak(
                ui,
                "Nenhum computador foi pareado com este, então um computador novo vai poder pedir.",
            );
        }
        if button(ui, Look::Primary, ready, "Ficar visível por 2 minutos") {
            asks.push(Command::Receive {
                pairing: self.newcomers || !known,
            });
            self.newcomers = false;
        }
        weak(
            ui,
            "Enquanto isso, este computador aparece para quem está na mesma rede. Nada é permitido sem \
             você confirmar aqui.",
        );
    }

    /// O que aconteceu desde a última vez que a pessoa olhou.
    pub(crate) fn news(&mut self, ui: &mut Ui, view: &Snapshot, asks: &mut Asks) {
        let mut closed = false;
        if let Some(outcome) = &view.outcome {
            let tone = match outcome.is_expected() {
                true => Tone::Plain,
                false => Tone::Warning,
            };
            closed |= parts::banner(ui, tone, &outcome.to_string());
            // Nada continua sozinho às cegas: a pessoa pede, e a do outro lado permite outra vez.
            let ready = !view.locked && self.is_settled(ui.ctx());
            if !outcome.online
                && view.online.is_none()
                && outcome.lost_sight()
                && button(ui, Look::Plain, ready, "Controlar sem a imagem")
            {
                self.want_video = false;
                asks.push(Command::Connect {
                    peer: outcome.peer,
                    at: None,
                    video: false,
                });
            }
        }
        if let Some(notice) = &view.notice {
            let (tone, text) = match notice {
                Notice::Problem(failure) => (Tone::Warning, failure.to_string()),
                Notice::Paired(name) => (
                    Tone::Good,
                    format!("{name} está pareado com este computador."),
                ),
                Notice::StuckKeys => (
                    Tone::Danger,
                    "Uma tecla pode ter ficado pressionada aqui. Aperte e solte Shift, Ctrl, Alt e as teclas \
                     que estavam em uso."
                        .into(),
                ),
            };
            closed |= parts::banner(ui, tone, &text);
        }
        if closed {
            asks.push(Command::Dismiss);
        }
        if view.me.ephemeral {
            parts::note(
                ui,
                Tone::Warning,
                "Esta instalação é temporária. Os computadores salvos serão esquecidos ao fechar.",
            );
        }
    }
}

fn visible(ui: &mut Ui, view: &Snapshot, receiving: &Receiving, asks: &mut Asks) {
    let stop = beside(
        ui,
        |ui| button(ui, Look::Plain, true, "Parar"),
        |ui| {
            if view.code_listening {
                ui.label(semibold("Recebendo por código", 16.));
                weak(ui, "Seu nome não é anunciado na rede.");
                return;
            }
            ui.label(semibold(format!("Visível como {}", view.me.nickname), 16.));
            match receiving.until {
                Some(until) => weak(ui, format!("Fecha em {}", text::left(until))),
                None => weak(ui, "Disponível sem prazo para computadores pareados."),
            }
        },
    );
    if stop {
        asks.push(Command::StopReceiving);
    }
    ui.label("No outro computador, escolha este na lista ou digite:");
    for address in &receiving.addresses {
        let address = match address.port() {
            PORT => address.ip().to_string(),
            _ => address.to_string(),
        };
        ui.label(RichText::new(address).monospace().size(20.0));
    }
    if receiving.pairing {
        weak(ui, "Um computador novo pode pedir para parear.");
    }
}

/// Escolha da rede. Nada acontece antes dela, e o programa nunca troca sozinho.
pub(crate) fn network(ui: &mut Ui, view: &Snapshot, asks: &mut Asks) {
    if view.interfaces.is_empty() {
        parts::note(
            ui,
            Tone::Warning,
            "Este computador não está em nenhuma rede. Conecte o cabo ou o Wi-Fi.",
        );
        return;
    }
    let chosen = view
        .interfaces
        .iter()
        .find(|i| Some(&i.name) == view.interface.as_ref());
    let label = ui.label(semibold("Rede usada pelos dois computadores", 15.));
    let shown = ComboBox::from_id_salt("rede")
        .selected_text(chosen.map_or("Escolha a rede".into(), text::network))
        .width(ui.available_width().min(360.0))
        .show_ui(ui, |ui| {
            for interface in &view.interfaces {
                let is_chosen = Some(&interface.name) == view.interface.as_ref();
                let clicked = ui
                    .selectable_label(is_chosen, text::network(interface))
                    .clicked();
                if clicked && !is_chosen {
                    asks.push(Command::Network(interface.name.clone()));
                }
            }
        });
    shown.response.labelled_by(label.id);
}

/// O que falta do sistema para uma função, se faltar algo.
fn permission(ui: &mut Ui, view: &Snapshot, function: Function, asks: &mut Asks) {
    let status = view
        .abilities
        .as_ref()
        .and_then(|a| a.list.iter().find(|c| c.function == function));
    let Some(status) = status else { return };
    match status.availability {
        Availability::Granted => {}
        // Pode estar tudo certo: explica o que fazer se não estiver, sem parecer um problema.
        Availability::Unverified => status.help.iter().for_each(|help| weak(ui, help)),
        _ => card(ui, |ui| crate::settings::ability(ui, status, asks)),
    }
}
