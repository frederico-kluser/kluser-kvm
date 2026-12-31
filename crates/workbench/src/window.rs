//! O aplicativo sem monitor, operado pelos nomes que um leitor de tela diria.

use egui::accesskit::Role;
use egui::{Key, Modifiers, Rect};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use kkvm_engine::{Config, Engine};
use kkvm_ui::{App, apply_theme};

/// Todo texto na tela, na ordem do leitor de tela.
pub fn texts<S>(harness: &Harness<'_, S>) -> Vec<String> {
    let nodes = harness.root().children_recursive();
    nodes
        .map(|node| node.accesskit_node())
        // As linhas de um texto, que já veio inteiro.
        .filter(|node| node.role() != Role::TextRun)
        .filter_map(|node| node.label().or_else(|| node.value()))
        .collect()
}

/// Um botão, uma caixa ou um campo, pelo nome.
pub fn control<'h, S>(harness: &'h Harness<'_, S>, name: &'h str) -> Option<Node<'h>> {
    harness
        .query_by(move |node| node.role() != Role::Label && node.label().as_deref() == Some(name))
}

/// Uma janela com o motor dela. Precisa de voltas frequentes: uma janela parada encerra a sessão.
pub struct Window(Harness<'static, App>);

impl Window {
    /// Só a bancada pode começar em loopback HTTP. O formulário do produto exige HTTPS.
    pub fn enter_loopback(&self, profile: kkvm_engine::ServerProfile) {
        self.0
            .state()
            .engine()
            .ask(kkvm_engine::Command::GoOnline(profile));
    }

    /// Simula a abertura da janela local, sem anúncio.
    pub fn receive_by_code(&self) {
        self.0
            .state()
            .engine()
            .ask(kkvm_engine::Command::CodeReception(true));
    }

    /// Abre o aplicativo.
    pub fn open(config: Config) -> Self {
        let app = App::new(Engine::start(config).expect("motor"));
        let harness = Harness::builder()
            // Alta o bastante para nada precisar de rolagem.
            .with_size([720.0, 1_100.0])
            .with_context_setup(apply_theme)
            .build_ui_state(
                |ui, app: &mut App| {
                    app.logic(ui.ctx());
                    app.ui(ui);
                },
                app,
            );
        Self(harness)
    }

    /// Uma fase de medição só conta enquanto o controle continua ativo.
    /// Em caso de parada, informe apenas a causa, sem reproduzir o conteúdo da tela.
    pub fn require_control(&self) {
        let view = self.0.state().engine().view();
        let stage = view.session.as_ref().map(|session| session.stage);
        assert!(
            stage == Some(kkvm_engine::Stage::Active),
            "controle interrompido, etapa {stage:?}, causa e motivo {:?}",
            view.outcome.as_ref().map(|outcome| (
                outcome.cause,
                outcome
                    .ending
                    .map(|end| (end.reason, end.by_peer, end.tally))
            )),
        );
    }

    /// Uma volta do laço da janela.
    pub fn turn(&mut self) {
        self.0.step();
    }

    /// Desenha até a tela parar e confere que todo controle tem nome.
    pub fn settle(&mut self) {
        self.0.run_ok();
    }

    /// Tudo o que está escrito.
    pub fn texts(&self) -> Vec<String> {
        texts(&self.0)
    }

    /// Se algo na tela contém este texto.
    pub fn shows(&self, text: &str) -> bool {
        self.texts().iter().any(|t| t.contains(text))
    }

    /// Se o controle existe e está ligado.
    pub fn is_on(&self, name: &str) -> Option<bool> {
        control(&self.0, name).map(|node| !node.accesskit_node().is_disabled())
    }

    /// Clica, se o controle estiver ligado. Devolve se clicou.
    pub fn click(&mut self, name: &str) -> bool {
        if self.is_on(name) != Some(true) {
            return false;
        }
        if let Some(node) = control(&self.0, name) {
            node.click();
        }
        self.0.remove_cursor();
        self.turn();
        true
    }

    /// Troca o que está escrito em um campo, se ele estiver ligado. Devolve se trocou.
    pub fn write(&mut self, name: &str, text: &str) -> bool {
        if !self.click(name) {
            return false;
        }
        self.0.key_press_modifiers(Modifiers::COMMAND, Key::A);
        if let Some(field) = control(&self.0, name) {
            field.type_text(text);
        }
        self.turn();
        true
    }

    /// Aperta e solta uma tecla com a janela na frente.
    pub fn key(&mut self, key: Key) {
        self.0.key_press(key);
        self.turn();
    }

    /// A janela ganha ou perde o foco.
    pub fn focus(&mut self, focused: bool) {
        self.0.input_mut().focused = focused;
        self.turn();
    }

    /// Onde algo com este nome aparece, em pontos.
    pub fn place(&self, name: &str) -> Option<Rect> {
        control(&self.0, name).map(|node| node.rect())
    }

    /// A janela muda de tamanho, em pontos, ou vai para um monitor com outra escala.
    pub fn resize(&mut self, size: [f32; 2], scale: f32) {
        let input = self.0.input_mut();
        let window = input.viewports.entry(input.viewport_id).or_default();
        window.native_pixels_per_point = Some(scale);
        self.0.set_size(size.into());
        self.turn();
    }
}
