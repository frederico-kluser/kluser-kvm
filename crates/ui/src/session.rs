//! Telas de uma sessão, do pedido ao fim.

use std::time::{Duration, Instant};

use egui::accesskit::Role as Kind;
use egui::{
    Align, CentralPanel, Color32, Context, CursorIcon, EventFilter, Frame, Key, Layout, Margin,
    Panel, Rect, RichText, Sense, Ui, UiBuilder, ViewportCommand, WidgetInfo, vec2,
};
use kkvm_engine::{Command, ImageEnd, ImageStage, SessionView, Snapshot, Stage};
use kkvm_ipc::{Rehearsal, Waiting};
use kkvm_media::Screen;
use kkvm_net::{Reach, RelayTransport, RouteKind};
use kkvm_platform::{Function, KeyUsage, Limitation};
use kkvm_session::{Grants, Role};

use crate::parts::{self, Look, Tone, beside, button, card, section, weak};
use crate::theme::{self, palette};
use crate::viewer::mouse_unit;
use crate::{Asks, SETTLE, Screens, Start, text};

/// Tempo para a janela crescer antes de o controle começar.
const GROW: Duration = Duration::from_millis(350);
/// Sem resposta do motor até aqui, ele não aceitou começar.
const ANSWER: Duration = Duration::from_secs(2);
/// Largura da miniatura, antes de começar.
const PREVIEW: f32 = 220.0;

impl Screens {
    pub(crate) fn session(
        &mut self,
        ui: &mut Ui,
        view: &Snapshot,
        session: &SessionView,
        asks: &mut Asks,
    ) {
        let name = &session.nickname;
        let in_place = session.role == Role::Controller
            && match session.stage {
                Stage::Active => true,
                Stage::Arming => picture(session).is_some(),
                Stage::Ready => {
                    ((!session.grants.input || self.viewing) && picture(session).is_some())
                        || self.is_starting(ui.ctx(), session, asks)
                }
                _ => false,
            };
        if in_place {
            return self.controlling(ui, view, session, asks);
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
                    "Aguardando a autorização do outro computador.",
                ),
                (_, Stage::Invited) => self.invited(ui, view, session, asks),
                (_, Stage::Connecting) => {
                    parts::heading(ui, &format!("Conectando com {name}"), "Só um instante.");
                }
                (Role::Controller, Stage::Ready) if !session.grants.input => {
                    parts::heading(
                        ui,
                        &format!("Abrindo a tela de {name}"),
                        "O teclado e o mouse continuam neste computador.",
                    );
                    crate::motion::spinner(ui);
                }
                (Role::Receiver, Stage::Ready) if !session.grants.input => {
                    parts::heading(
                        ui,
                        &format!("{name} está vendo sua tela"),
                        "Somente imagem. O teclado e o mouse continuam com você.",
                    );
                    shown(ui, session, asks);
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
            if session.reach.is_some() && session.stage != Stage::Active {
                weak(ui, connection(session));
            }
            if let Some(until) = session.until
                && (session.grants.input || session.stage == Stage::Invited)
            {
                weak(ui, format!("Restam {}", text::left(until)));
            }
        });
    }

    fn invited(&mut self, ui: &mut Ui, view: &Snapshot, session: &SessionView, asks: &mut Asks) {
        let name = &session.nickname;
        if !session.grants.input {
            parts::heading(
                ui,
                &format!("{name} quer ver sua tela"),
                "Somente imagem. O teclado e o mouse continuam com você.",
            );
            if !view.can_show {
                weak(ui, "Este computador não pode compartilhar a tela agora.");
                return;
            }
            if view.pending_display.is_some() {
                crate::motion::spinner(ui);
                weak(
                    ui,
                    "Confirme no sistema a permissão para compartilhar a tela.",
                );
                return;
            }
            let save = view.code_listening
                && view.can_save_display
                && !view.me.ephemeral
                && session.reach.is_none();
            if save {
                card(ui, |ui| {
                    ui.checkbox(&mut self.remember_screen, "Sempre permitir a visualização");
                    weak(
                        ui,
                        format!(
                            "{name} poderá ver o monitor principal nesta rede sem pedir de novo. Você pode revogar em Início."
                        ),
                    );
                });
            }
            let save = save && self.remember_screen;
            let action = if save {
                "Permitir e salvar"
            } else {
                "Permitir uma vez"
            };
            let ready = self.is_settled(ui.ctx());
            if button(ui, Look::Primary, ready, action) {
                asks.push(if save {
                    Command::RememberScreen(session.peer)
                } else {
                    Command::Decide(Some(Grants {
                        input: false,
                        video: true,
                    }))
                });
            }
            return;
        }
        parts::heading(
            ui,
            &format!("{name} quer usar este computador"),
            "Escolha o que permitir. Vale só para esta sessão.",
        );
        if session.reach == Some(Reach::Any) {
            parts::note(
                ui,
                Tone::Warning,
                "Pela internet, a conexão direta revela o endereço de rede ao par. Se preferir ocultá-lo, recuse e peça um convite só por relay.",
            );
        }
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
            ui.horizontal_wrapped(|ui| {
                if button(ui, look, !listening, text) {
                    asks.push(Command::Rehearse);
                }
                if picture(session).is_some() && button(ui, Look::Plain, true, "Ampliar imagem") {
                    self.viewing = true;
                }
            });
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
            card(ui, |ui| self.watched(ui, view, session, asks));
        }
        card(ui, |ui| {
            ui.label(RichText::new("2. Comece").strong());
            weak(
                ui,
                format!("O que você digitar e o ponteiro vão para {name}, até você apertar {key}."),
            );
            let grows = picture(session).is_some() && !is_large(ui.ctx());
            if grows {
                ui.checkbox(&mut self.keep_size, "Começar sem aumentar esta janela");
            }
            // Começar agora seria começar sem a imagem que está para chegar.
            let whole = matches!(image, ImageStage::Off | ImageStage::Live);
            let ready = session.proven && whole && self.is_settled(ui.ctx());
            if button(ui, Look::Primary, ready, "Começar a controlar") {
                if grows && !self.keep_size {
                    self.grown = true;
                    ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(true));
                }
                match picture(session) {
                    Some(_) => {
                        self.start = Some(Start {
                            since: Instant::now(),
                            asked: false,
                        });
                        ui.ctx().request_repaint();
                    }
                    None => asks.push(Command::Arm(session.mode)),
                }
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

    /// Com imagem, começar tem um passo antes: a janela cresce e a imagem vai para o lugar em que fica. Com o
    /// teclado já preso, uma janela parada enquanto cresce encerraria o controle, e o ponteiro daria um salto
    /// quando o tamanho da imagem mudasse.
    fn is_starting(&mut self, ctx: &Context, session: &SessionView, asks: &mut Asks) -> bool {
        let Some(start) = &mut self.start else {
            return false;
        };
        let waited = start.since.elapsed();
        let live = session.image.stage == ImageStage::Live && picture(session).is_some();
        // A imagem caiu ou o motor não aceitou. A pessoa decide de novo, e um clique atrasado não decide por ela.
        if !live || waited > GROW + ANSWER {
            self.start = None;
            self.calm = Some(Instant::now() + SETTLE);
            return false;
        }
        if waited >= GROW && !start.asked {
            start.asked = true;
            asks.push(Command::Arm(session.mode));
        }
        ctx.request_repaint_after(GROW.saturating_sub(waited).max(Duration::from_millis(30)));
        true
    }

    /// A imagem da tela do outro computador, antes de começar.
    fn watched(&mut self, ui: &mut Ui, view: &Snapshot, session: &SessionView, asks: &mut Asks) {
        let Some(screen) = picture(session) else {
            return about_image(ui, session, asks);
        };
        let width = PREVIEW.min(ui.available_width() * 0.45);
        let preview = |ui: &mut Ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(width, width * 0.6), Sense::hover());
            ui.painter().rect_filled(rect, 6.0, theme::NEUTRAL);
            self.draw(ui, view, session, screen, rect);
        };
        beside(ui, preview, |ui| about_image(ui, session, asks));
    }

    /// Desenha a tela do outro computador no meio deste espaço, com um nome para o leitor de tela. Devolve onde
    /// ela ficou.
    fn draw(
        &mut self,
        ui: &mut Ui,
        view: &Snapshot,
        session: &SessionView,
        screen: &Screen,
        within: Rect,
    ) -> Option<Rect> {
        let unit = mouse_unit(ui.ctx(), view);
        let place = self.viewer.show(ui.painter(), screen, within, unit)?;
        let shown = ui.interact(place, ui.scope_id().with("imagem"), Sense::hover());
        let name = format!("Tela de {}", session.nickname);
        shown.widget_info(|| WidgetInfo::labeled(Kind::Image, true, &name));
        Some(place)
    }

    /// Quem controla vê o outro computador, ou uma superfície neutra.
    fn controlling(
        &mut self,
        ui: &mut Ui,
        view: &Snapshot,
        session: &SessionView,
        asks: &mut Asks,
    ) {
        let active = session.stage == Stage::Active;
        let pressed = |key| ui.input(|i| i.key_pressed(key));
        // A tecla nem deveria chegar aqui: quem a trata é o processo de entrada. Se chegar, vale do mesmo jeito.
        let back = text::window_key(view.me.exit_key).is_some_and(pressed);
        // Durante o controle, Esc é do outro computador.
        if back || (!active && pressed(Key::Escape)) {
            asks.push(Command::Stop);
        }
        let frame = Frame::new().fill(theme::NEUTRAL);
        CentralPanel::no_frame().frame(frame).show(ui, |ui| {
            if active {
                take_keyboard(ui);
            }
            ui.visuals_mut().override_text_color = Some(theme::ON_NEUTRAL);
            match picture(session) {
                Some(screen) => self.over_image(ui, view, session, screen, asks),
                None => without_image(ui, view, session, asks),
            }
        });
    }

    /// A tela do outro computador, com a saída sempre à vista.
    fn over_image(
        &mut self,
        ui: &mut Ui,
        view: &Snapshot,
        session: &SessionView,
        screen: &Screen,
        asks: &mut Asks,
    ) {
        let name = &session.nickname;
        let crossing = session.stage == Stage::Arming
            && limitations(view, session).contains(&Limitation::CrossEdge);
        let title = match session.stage {
            Stage::Active => {
                let key = text::key_name(view.me.exit_key);
                format!("Controlando {name} · {key} para voltar")
            }
            Stage::Arming => missing(session),
            Stage::Ready if !session.grants.input || self.viewing => {
                format!("Vendo a tela de {name} · Somente imagem")
            }
            _ => "Um instante…".into(),
        };
        let detail = match crossing {
            true => Limitation::CrossEdge.describe().into(),
            false => connection(session),
        };
        let bar = Frame::new().inner_margin(Margin::symmetric(12, 8));
        let stop = bar.show(ui, |ui| {
            beside(
                ui,
                |ui| button(ui, Look::Danger, true, "Encerrar"),
                |ui| {
                    ui.label(RichText::new(title).size(17.0));
                    ui.label(quiet(detail));
                },
            )
        });
        if stop.inner {
            asks.push(Command::Stop);
        }
        if session.stage == Stage::Ready
            && session.grants.input
            && self.viewing
            && button(ui, Look::Plain, true, "Preparar controle")
        {
            self.viewing = false;
        }
        let within = ui.available_rect_before_wrap();
        let Some(place) = self.draw(ui, view, session, screen, within) else {
            return;
        };
        if session.stage == Stage::Active {
            // O ponteiro que vale é o de lá, que já vem na imagem.
            ui.ctx().set_cursor_icon(CursorIcon::None);
        }
        if let Some(text) = on_hold(session) {
            if session.image.stage == ImageStage::Stalled {
                ui.painter()
                    .rect_filled(place, 0.0, Color32::from_black_alpha(150));
            }
            over(ui, within, &text);
        }
    }
}

/// O teclado fica com a superfície inteira, e nenhum botão reage a ele.
fn take_keyboard(ui: &mut Ui) {
    let surface = ui.interact(
        ui.max_rect(),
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
}

/// A tela do outro computador, se alguma imagem dela já chegou.
fn picture(session: &SessionView) -> Option<&Screen> {
    let screen = session.image.screen.as_ref();
    screen.filter(|screen| screen.latest().is_some())
}

/// Se a janela já ocupa a tela.
fn is_large(ctx: &Context) -> bool {
    ctx.input(|i| {
        let window = i.viewport();
        window.maximized == Some(true) || window.fullscreen == Some(true)
    })
}

/// Um aviso no meio da imagem, em um fundo que deixa ler.
fn over(ui: &mut Ui, within: Rect, text: &str) {
    let width = (within.width() - 24.0).min(420.0);
    let area = Rect::from_center_size(within.center(), vec2(width, within.height()));
    let builder = UiBuilder::new()
        .max_rect(area)
        .layout(Layout::top_down(Align::Center));
    ui.scope_builder(builder, |ui| {
        ui.add_space(area.height() * 0.35);
        let frame = Frame::new()
            .fill(theme::NEUTRAL)
            .corner_radius(8)
            .inner_margin(14);
        frame.show(ui, |ui| ui.label(text));
    });
}

/// Por que o mouse não faz efeito agora, se não faz.
fn on_hold(session: &SessionView) -> Option<String> {
    let name = &session.nickname;
    match session.image.stage {
        ImageStage::Stalled => Some(format!(
            "A imagem parou de chegar. O mouse espera por ela, e o teclado continua em {name}."
        )),
        ImageStage::Live if session.image.held => Some(format!(
            "O monitor de {name} mudou. O mouse espera a imagem acompanhar."
        )),
        _ => None,
    }
}

fn quiet(text: impl Into<String>) -> RichText {
    RichText::new(text).color(theme::WEAK_ON_NEUTRAL)
}

/// Em que pé está a imagem da tela do outro computador, e o que fazer com ela.
fn about_image(ui: &mut Ui, session: &SessionView, asks: &mut Asks) {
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
        (ImageStage::Stalled, _) => (
            Tone::Warning,
            format!(
                "A imagem desta tela parou em {name}: a rede ou este computador não dá conta dela agora. Ela \
                 volta sozinha."
            ),
            Some("Parar de mostrar a tela"),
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

/// O que falta para o controle começar.
fn missing(session: &SessionView) -> String {
    match session.waiting {
        Some(Waiting::Neutral) => "Solte todas as teclas e os botões do mouse.".into(),
        Some(Waiting::Peer) => format!("Esperando {} confirmar.", session.nickname),
        // Em alguns sistemas aparece um pedido de autorização, ou é preciso levar o ponteiro até a borda.
        Some(Waiting::Capture) | None => "Esperando o sistema liberar o teclado e o mouse.".into(),
    }
}

fn arming(ui: &mut Ui, view: &Snapshot, session: &SessionView) {
    parts::heading(ui, "Quase lá", &missing(session));
    if limitations(view, session).contains(&Limitation::CrossEdge) {
        parts::note(ui, Tone::Warning, Limitation::CrossEdge.describe());
    }
}

/// Sem imagem, uma superfície que não disputa atenção com o outro computador.
fn without_image(ui: &mut Ui, view: &Snapshot, session: &SessionView, asks: &mut Asks) {
    let name = &session.nickname;
    Frame::new().inner_margin(24).show(ui, |ui| {
        ui.vertical_centered(|ui| {
            // Com a rota, o tempo e o atraso em duas linhas, ainda cabe o botão de saída.
            let height = ui.available_height();
            ui.add_space((height * 0.28).min((height - 242.0).max(0.0)));
            ui.label(RichText::new(format!("Controlando {name}")).size(28.0));
            let back = format!("{} para voltar", text::key_name(view.me.exit_key));
            ui.label(RichText::new(back).size(20.0));
            ui.add_space(12.0);
            ui.label(quiet(connection(session)));
            ui.label(quiet(match session.image.ended {
                Some(end) => end.describe(session.role, name),
                None => "Sem imagem da tela de lá.".into(),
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
    let route = Some(
        match (session.reach, session.route) {
            (None, _) => "Rede local",
            (Some(Reach::RelayOnly), None) => "Internet · só por relay",
            (Some(Reach::Any), None) => "Internet · direta ou relay",
            (_, Some(RouteKind::Direct)) => "Internet · direta",
            (_, Some(RouteKind::Relay(RelayTransport::Udp))) => "Internet · relay UDP",
            (_, Some(RouteKind::Relay(RelayTransport::Tcp))) => "Internet · relay TCP",
            (_, Some(RouteKind::Relay(RelayTransport::Tls))) => "Internet · relay TLS",
        }
        .into(),
    );
    let parts: Vec<_> = [route, time, trip].into_iter().flatten().collect();
    parts.join(" · ")
}

/// Como quem é controlado retoma o computador. Não promete a tecla onde ela pode não ser vista.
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
