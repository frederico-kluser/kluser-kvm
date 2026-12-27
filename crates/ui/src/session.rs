//! Telas de uma sessão, do pedido ao fim.

use egui::{CentralPanel, EventFilter, Frame, Key, Panel, RichText, Sense, Ui};
use kkvm_engine::{Command, ImageEnd, ImageStage, SessionView, Snapshot, Stage};
use kkvm_ipc::{Rehearsal, Waiting};
use kkvm_platform::{Function, KeyUsage, Limitation};
use kkvm_session::{Grants, Role};

use crate::parts::{self, Look, Tone, button, card, section, weak};
use crate::theme::{self, palette};
use crate::{Asks, Screens, text};

impl Screens {
    pub(crate) fn session(
        &mut self,
        ui: &mut Ui,
        view: &Snapshot,
        session: &SessionView,
        asks: &mut Asks,
    ) {
        let name = &session.nickname;
        if session.role == Role::Controller && session.stage == Stage::Active {
            return controlling(ui, view, session, asks);
        }
        // Sair fica sempre no mesmo lugar, longe dos botões que autorizam, e nunca espera.
        Panel::bottom("sair").show(ui, |ui| {
            let (text, ask) = match session.stage {
                Stage::Invited => ("Recusar", Command::Decide(None)),
                Stage::Asking | Stage::Connecting => ("Cancelar", Command::Stop),
                _ => ("Encerrar", Command::Stop),
            };
            // Durante o controle, Esc pode ser de quem está controlando.
            let escaped =
                session.stage != Stage::Active && ui.input(|i| i.key_pressed(Key::Escape));
            ui.add_space(4.0);
            let clicked = button(ui, Look::Danger, session.stage != Stage::Leaving, text);
            ui.add_space(4.0);
            if clicked || escaped {
                asks.push(ask);
            }
        });
        parts::page(ui, |ui| {
            match (session.role, session.stage) {
                (_, Stage::Asking) => parts::heading(
                    ui,
                    &format!("Esperando {name}"),
                    "A pessoa no outro computador precisa permitir.",
                ),
                (_, Stage::Invited) => self.invited(ui, view, session, asks),
                (_, Stage::Connecting) => {
                    parts::heading(ui, &format!("Conectando com {name}"), "Só um instante.");
                }
                (Role::Controller, Stage::Ready) => self.preparing(ui, view, session, asks),
                (Role::Controller, Stage::Arming | Stage::Active) => arming(ui, view, session),
                (Role::Receiver, Stage::Ready | Stage::Arming) => {
                    parts::heading(
                        ui,
                        &format!("{name} vai usar este computador"),
                        "O controle começa quando a pessoa lá confirmar.",
                    );
                    shown(ui, session, asks);
                    ui.label(how_to_stop(view, session));
                    exceptions(ui, view, session);
                }
                (Role::Receiver, Stage::Active) => controlled(ui, view, session, asks),
                (_, Stage::Leaving) => parts::heading(ui, "Encerrando", "Soltando as teclas."),
            }
            if let Some(until) = session.until {
                weak(ui, format!("Restam {}", text::left(until)));
            }
        });
    }

    fn invited(&mut self, ui: &mut Ui, view: &Snapshot, session: &SessionView, asks: &mut Asks) {
        let name = &session.nickname;
        parts::heading(
            ui,
            &format!("{name} quer usar este computador"),
            "Escolha o que permitir. Vale só para esta sessão.",
        );
        let video = session.grants.video && view.can_show;
        card(ui, |ui| {
            ui.checkbox(&mut self.allow_input, "Teclado e mouse");
            if video {
                ui.checkbox(&mut self.allow_video, "Imagem da tela");
                weak(ui, "Depois o sistema pergunta qual monitor mostrar.");
            } else if session.grants.video {
                let text = format!(
                    "{name} também pediu a imagem da tela, mas este computador não consegue mostrá-la."
                );
                weak(ui, text);
            }
        });
        let ready = self.allow_input && self.is_settled(ui.ctx());
        if button(ui, Look::Primary, ready, "Permitir") {
            asks.push(Command::Decide(Some(Grants {
                input: true,
                video: video && self.allow_video,
            })));
        }
        ui.label(how_to_stop(view, session));
        exceptions(ui, view, session);
    }

    /// O último passo antes do controle: comprovar que dá para sair dele.
    fn preparing(&mut self, ui: &mut Ui, view: &Snapshot, session: &SessionView, asks: &mut Asks) {
        let name = &session.nickname;
        let key = text::key_name(view.me.exit_key);
        let shared = match session.grants.video {
            true => "Teclado, mouse e imagem da tela permitidos.",
            false => "Teclado e mouse permitidos.",
        };
        parts::heading(ui, &format!("Conectado com {name}"), shared);

        card(ui, |ui| {
            ui.label(RichText::new("1. Teste a tecla de saída").strong());
            let (tone, status) = match session.rehearsal {
                Some(Rehearsal::Listening) => (Tone::Warning, format!("Aperte e solte {key}.")),
                Some(Rehearsal::Pressed) => (Tone::Warning, format!("Agora solte {key}.")),
                Some(Rehearsal::InWindow) if !session.proven => {
                    if self.saw_key(ui, view.me.exit_key) {
                        asks.push(Command::KeySeen);
                    }
                    let text = format!("Com esta janela na frente, aperte e solte {key}.");
                    (Tone::Warning, text)
                }
                Some(Rehearsal::Refused(error)) => (
                    Tone::Danger,
                    format!("O sistema não deixou observar o teclado: {error}."),
                ),
                _ if session.proven => (Tone::Good, format!("{key} funciona neste teclado.")),
                _ => (
                    Tone::Plain,
                    format!("{key} devolve o teclado e o mouse a você, mesmo se a rede cair."),
                ),
            };
            parts::note(ui, tone, &status);
            let listening = matches!(
                session.rehearsal,
                Some(Rehearsal::Listening | Rehearsal::Pressed)
            );
            let (look, text) = match session.proven {
                true => (Look::Plain, "Testar de novo"),
                false => (Look::Primary, "Testar a tecla"),
            };
            if button(ui, look, !listening, text) {
                asks.push(Command::Rehearse);
            }
            if !session.proven {
                weak(
                    ui,
                    format!(
                        "Nada acontece ao apertar {key}? Em alguns teclados é preciso segurar Fn. Para usar \
                         outra tecla, encerre e troque em Ajustes."
                    ),
                );
            }
        });
        let image = session.image.stage;
        if session.grants.video || session.image.ended.is_some() {
            card(ui, |ui| watched(ui, session, asks));
        }
        card(ui, |ui| {
            ui.label(RichText::new("2. Comece").strong());
            weak(
                ui,
                format!("O que você digitar e o ponteiro vão para {name}, até você apertar {key}."),
            );
            // Começar agora seria começar sem a imagem que está para chegar.
            let coming = matches!(image, ImageStage::Choosing | ImageStage::Opening);
            let ready = session.proven && !coming && self.is_settled(ui.ctx());
            if button(ui, Look::Primary, ready, "Começar a controlar") {
                asks.push(Command::Arm(session.mode));
            }
        });
        exceptions(ui, view, session);
        weak(ui, connection(session));
    }

    /// Se a tecla desceu e subiu com esta janela na frente.
    fn saw_key(&mut self, ui: &Ui, key: KeyUsage) -> bool {
        let Some(key) = text::window_key(key) else {
            return false;
        };
        let (pressed, released) = ui.input(|i| (i.key_pressed(key), i.key_released(key)));
        let down = self.key_is_down || pressed;
        self.key_is_down = down && !released;
        down && released
    }
}

/// A imagem da tela do outro computador, antes de começar.
fn watched(ui: &mut Ui, session: &SessionView, asks: &mut Asks) {
    let name = &session.nickname;
    ui.label(RichText::new("Imagem da tela").strong());
    let ended = session.image.ended;
    let (tone, status) = match session.image.stage {
        ImageStage::Choosing => (
            Tone::Plain,
            format!("A pessoa em {name} está escolhendo o que mostrar."),
        ),
        ImageStage::Opening => (Tone::Plain, "A imagem está a caminho.".into()),
        ImageStage::Live => (Tone::Good, "A imagem está chegando.".into()),
        ImageStage::Stalled => (Tone::Warning, "A imagem parou de chegar.".into()),
        ImageStage::Off => match ended {
            Some(end) => (tone_of(end), end.describe(session.role, name)),
            None => (Tone::Plain, "Nenhuma imagem foi pedida.".into()),
        },
    };
    parts::note(ui, tone, &status);
    if session.image.stage != ImageStage::Off {
        if button(ui, Look::Plain, true, "Seguir sem a imagem") {
            asks.push(Command::StopImage);
        }
    } else if session.grants.video
        && ended.is_none_or(ImageEnd::can_retry)
        && button(ui, Look::Plain, true, "Pedir a imagem de novo")
    {
        asks.push(Command::AskImage);
    }
}

/// A imagem da tela deste computador, com a saída sempre ao lado.
fn shown(ui: &mut Ui, session: &SessionView, asks: &mut Asks) {
    let name = &session.nickname;
    let (tone, status, stop) = match (session.image.stage, session.image.ended) {
        (ImageStage::Off, Some(end)) if !end.is_choice() => {
            (tone_of(end), end.describe(session.role, name), None)
        }
        (ImageStage::Off, _) => return weak(ui, "A imagem da tela não é compartilhada."),
        (ImageStage::Choosing, _) => (
            Tone::Warning,
            "Escolha o que mostrar na janela do sistema.".into(),
            Some("Não mostrar a tela"),
        ),
        _ => (
            Tone::Danger,
            format!("A imagem desta tela aparece em {name}."),
            Some("Parar de mostrar a tela"),
        ),
    };
    parts::note(ui, tone, &status);
    if let Some(text) = stop
        && button(ui, Look::Plain, true, text)
    {
        asks.push(Command::StopImage);
    }
}

fn tone_of(end: ImageEnd) -> Tone {
    match end.is_choice() {
        true => Tone::Plain,
        false => Tone::Warning,
    }
}

fn arming(ui: &mut Ui, view: &Snapshot, session: &SessionView) {
    let name = &session.nickname;
    let status = match session.waiting {
        Some(Waiting::Neutral) => "Solte todas as teclas e os botões do mouse.".into(),
        Some(Waiting::Peer) => format!("Esperando {name} confirmar."),
        // Em alguns sistemas aparece um pedido de autorização, ou é preciso levar o ponteiro até a borda.
        Some(Waiting::Capture) | None => "Esperando o sistema liberar o teclado e o mouse.".into(),
    };
    parts::heading(ui, "Quase lá", &status);
    if limitations(view, session).contains(&Limitation::CrossEdge) {
        parts::note(ui, Tone::Warning, Limitation::CrossEdge.describe());
    }
}

/// Quem controla vê uma superfície neutra, e nada nela reage ao teclado.
fn controlling(ui: &mut Ui, view: &Snapshot, session: &SessionView, asks: &mut Asks) {
    let key = view.me.exit_key;
    // A tecla nem deveria chegar aqui: quem a trata é o processo de entrada. Se chegar, vale do mesmo jeito.
    if text::window_key(key).is_some_and(|key| ui.input(|i| i.key_pressed(key))) {
        asks.push(Command::Stop);
    }
    let frame = Frame::new().fill(theme::NEUTRAL).inner_margin(24);
    CentralPanel::no_frame().frame(frame).show(ui, |ui| {
        let everywhere = ui.max_rect();
        let surface = ui.interact(
            everywhere,
            ui.scope_id().with("superfície"),
            Sense::focusable_noninteractive(),
        );
        surface.request_focus();
        ui.memory_mut(|memory| {
            let all = EventFilter {
                tab: true,
                horizontal_arrows: true,
                vertical_arrows: true,
                escape: true,
            };
            memory.set_focus_lock_filter(surface.id, all);
        });
        ui.visuals_mut().override_text_color = Some(theme::ON_NEUTRAL);
        ui.vertical_centered(|ui| {
            ui.add_space(everywhere.height() * 0.28);
            let title = format!("Controlando {}", session.nickname);
            ui.label(RichText::new(title).size(28.0));
            let back = format!("{} para voltar", text::key_name(key));
            ui.label(RichText::new(back).size(20.0));
            ui.add_space(12.0);
            let quiet = |text: String| RichText::new(text).color(theme::WEAK_ON_NEUTRAL);
            ui.label(quiet(connection(session)));
            ui.label(quiet(match (session.image.stage, session.image.ended) {
                (ImageStage::Off, Some(end)) => end.describe(session.role, &session.nickname),
                (ImageStage::Off, None) => "Sem imagem da tela de lá.".into(),
                (ImageStage::Stalled, _) => "A imagem da tela de lá parou de chegar.".into(),
                _ => "A imagem da tela de lá está chegando.".into(),
            }));
            ui.add_space(24.0);
            if button(ui, Look::Danger, true, "Encerrar") {
                asks.push(Command::Stop);
            }
        });
    });
}

/// Quem é controlado vê o aviso o tempo todo.
fn controlled(ui: &mut Ui, view: &Snapshot, session: &SessionView, asks: &mut Asks) {
    let colors = palette(ui);
    let frame = Frame::new()
        .fill(colors.danger)
        .corner_radius(12)
        .inner_margin(16);
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.visuals_mut().override_text_color = Some(colors.on_danger);
        let title = format!("{} está usando este computador", session.nickname);
        ui.label(RichText::new(title).size(20.0));
        ui.label(how_to_stop(view, session));
    });
    shown(ui, session, asks);
    weak(ui, connection(session));
}

/// Por onde passa, há quanto tempo e com que atraso.
fn connection(session: &SessionView) -> String {
    let time = session.since.map(|since| text::clock(since.elapsed()));
    let trip = session.rtt.map(text::round_trip);
    let route = Some("Rede local".into());
    let parts: Vec<_> = [route, time, trip].into_iter().flatten().collect();
    parts.join(" · ")
}

/// Como quem é controlado retoma o computador. Não promete a tecla onde ela não é vista.
fn how_to_stop(view: &Snapshot, session: &SessionView) -> String {
    if limitations(view, session).contains(&Limitation::StopByButton) {
        return "Para encerrar, use o botão Encerrar desta janela.".into();
    }
    format!(
        "Para encerrar, aperte {} neste teclado ou use o botão Encerrar.",
        text::key_name(view.me.exit_key)
    )
}

/// O que não funciona como a pessoa poderia esperar.
fn exceptions(ui: &mut Ui, view: &Snapshot, session: &SessionView) {
    let list = limitations(view, session);
    let shown = |l: &&Limitation| !matches!(l, Limitation::StopByButton | Limitation::CrossEdge);
    if list.iter().any(|l| shown(&l)) {
        section(ui, "Bom saber");
    }
    for limitation in list.iter().filter(shown) {
        weak(ui, limitation.describe());
    }
}

/// As exceções do dispositivo aberto ou, antes dele, as do diagnóstico.
fn limitations(view: &Snapshot, session: &SessionView) -> Vec<Limitation> {
    if !session.limitations.is_empty() {
        return session.limitations.clone();
    }
    let function = match session.role {
        Role::Controller => Function::Control,
        Role::Receiver => Function::Receive,
    };
    let list = view.abilities.iter().flat_map(|a| &a.list);
    list.filter(|c| c.function == function)
        .flat_map(|c| c.limitations.clone())
        .collect()
}
