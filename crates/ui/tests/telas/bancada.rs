//! Duas janelas do aplicativo, sem tela de verdade, cada uma em um computador simulado.

use std::ops::Index;
use std::time::{Duration, Instant};

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use kkvm_engine::{Config, Engine};
use kkvm_platform::SessionKind;
use kkvm_session::Limits;
use kkvm_ui::{App, apply_theme};
use kkvm_workbench::{Computer, PATIENCE};

/// Quem começa controlando.
pub const A: usize = 0;
/// Quem começa recebendo.
pub const B: usize = 1;

/// Todo texto na tela, na ordem do leitor de tela.
pub fn texts<S>(harness: &Harness<'_, S>) -> Vec<String> {
    let nodes = harness.root().children_recursive();
    nodes
        .filter_map(|node| {
            let node = node.accesskit_node();
            node.label().or_else(|| node.value())
        })
        .collect()
}

/// Um botão, uma caixa ou um campo, pelo nome.
pub fn control<'h, S>(harness: &'h Harness<'_, S>, name: &'h str) -> Option<Node<'h>> {
    harness
        .query_by(move |node| node.role() != Role::Label && node.label().as_deref() == Some(name))
}

/// Uma janela do aplicativo.
pub struct Window {
    harness: Harness<'static, App>,
    pub computer: Computer,
}

impl From<(Computer, Config)> for Window {
    fn from((computer, config): (Computer, Config)) -> Self {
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
        Self { harness, computer }
    }
}

impl Window {
    pub fn texts(&self) -> Vec<String> {
        texts(&self.harness)
    }

    pub fn shows(&self, text: &str) -> bool {
        self.texts().iter().any(|t| t.contains(text))
    }

    /// Se o controle existe e está ligado.
    pub fn is_on(&self, name: &str) -> Option<bool> {
        control(&self.harness, name).map(|node| !node.accesskit_node().is_disabled())
    }

    /// Endereço que a tela de quem recebe mostra.
    fn address(&self) -> String {
        let texts = self.texts();
        let address = texts.iter().find(|t| t.starts_with("127.0.0.1"));
        address.expect("endereço na tela").clone()
    }

    /// Os doze grupos do número de segurança.
    pub fn number(&self) -> Vec<String> {
        let is_group = |t: &String| t.len() == 5 && t.bytes().all(|b| b.is_ascii_digit());
        self.texts().into_iter().filter(is_group).collect()
    }
}

/// As duas janelas, uma ao lado da outra.
pub struct Room([Window; 2]);

impl Index<usize> for Room {
    type Output = Window;

    fn index(&self, who: usize) -> &Window {
        &self.0[who]
    }
}

impl Room {
    /// Dois computadores já pareados: Mesa e Sala.
    pub fn paired() -> Self {
        Self::limited(Limits::default())
    }

    pub fn limited(limits: Limits) -> Self {
        Self(kkvm_workbench::group(["Mesa", "Sala"], limits).map(Window::from))
    }

    /// Dois computadores já pareados, com o primeiro em outro sistema.
    pub fn on(session: SessionKind) -> Self {
        let computers = kkvm_workbench::group(["Mesa", "Sala"], Limits::default());
        computers[A].0.desk.pretend(session);
        Self(computers.map(Window::from))
    }

    /// Dois computadores que nunca se viram.
    pub fn strangers() -> Self {
        Self(["Mesa", "Sala"].map(|name| Computer::new(name).into()))
    }

    /// Uma volta em cada janela. Uma janela parada encerraria a sessão.
    pub fn turn(&mut self) {
        for window in &mut self.0 {
            window.harness.step();
        }
    }

    pub fn until(&mut self, what: &str, test: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            self.turn();
            if test(self) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "esperando “{what}”\nA: {:#?}\nB: {:#?}",
                self[A].texts(),
                self[B].texts()
            );
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    /// Espera um texto aparecer. Com a tela parada, todo controle precisa ter nome.
    pub fn sees(&mut self, who: usize, text: &str) {
        self.until(text, |room| room[who].shows(text));
        self.0[who].harness.run_ok();
    }

    /// Espera o controle ligar e clica nele.
    pub fn click(&mut self, who: usize, name: &str) {
        self.until(name, |room| room[who].is_on(name) == Some(true));
        let harness = &self.0[who].harness;
        control(harness, name).expect("controle").click();
        harness.remove_cursor();
        self.turn();
    }

    /// Troca o que está escrito em um campo.
    pub fn write(&mut self, who: usize, name: &str, text: &str) {
        self.click(who, name);
        let harness = &self.0[who].harness;
        harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
        control(harness, name).expect("campo").type_text(text);
        self.turn();
    }

    /// Aperta e solta uma tecla com a janela na frente.
    pub fn key(&mut self, who: usize, key: Key) {
        self.0[who].harness.key_press(key);
        self.turn();
    }

    /// A janela ganha ou perde o foco.
    pub fn focus(&mut self, who: usize, focused: bool) {
        self.0[who].harness.input_mut().focused = focused;
        self.turn();
    }

    /// `b` fica visível, e `a` o encontra pelo endereço que aparece lá. Devolve o endereço.
    pub fn meet(&mut self, a: usize, b: usize) -> String {
        self.click(b, "Receber");
        // Depois de uma recusa, continua visível até o prazo.
        if !self[b].shows("Visível como") {
            self.click(b, "Ficar visível por 2 minutos");
        }
        self.sees(b, "Visível como");
        let address = self[b].address();
        self.click(a, "Controlar");
        self.write(
            a,
            "Ou digite o endereço que aparece no outro computador",
            &address,
        );
        self.click(a, "Procurar endereço");
        address
    }
}
