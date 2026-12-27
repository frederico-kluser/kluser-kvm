//! Duas janelas do aplicativo, sem monitor, cada uma em um computador simulado.

use std::ops::{Deref, Index};
use std::time::{Duration, Instant};

use egui::Key;
use kkvm_engine::Config;
use kkvm_platform::SessionKind;
use kkvm_session::Limits;
use kkvm_workbench::studio::Projector;
use kkvm_workbench::window::Window;
use kkvm_workbench::{Computer, PATIENCE};

/// Quem começa controlando.
pub const A: usize = 0;
/// Quem começa recebendo.
pub const B: usize = 1;

/// Um computador com o aplicativo aberto.
pub struct Seat {
    window: Window,
    pub computer: Computer,
}

impl Deref for Seat {
    type Target = Window;

    fn deref(&self) -> &Window {
        &self.window
    }
}

impl From<(Computer, Config)> for Seat {
    fn from((computer, config): (Computer, Config)) -> Self {
        let window = Window::open(config);
        Self { window, computer }
    }
}

impl Seat {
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

/// Os dois, um ao lado do outro.
pub struct Room([Seat; 2]);

impl Index<usize> for Room {
    type Output = Seat;

    fn index(&self, who: usize) -> &Seat {
        &self.0[who]
    }
}

impl Room {
    /// Dois computadores já pareados: Mesa e Sala.
    pub fn paired() -> Self {
        Self::limited(Limits::default())
    }

    pub fn limited(limits: Limits) -> Self {
        Self(kkvm_workbench::group(["Mesa", "Sala"], limits).map(Seat::from))
    }

    /// Dois computadores já pareados, com outra captura e outro decodificador.
    pub fn with(change: impl FnOnce([&Projector; 2])) -> Self {
        let computers = kkvm_workbench::group(["Mesa", "Sala"], Limits::default());
        change([&computers[A].0.projector, &computers[B].0.projector]);
        Self(computers.map(Seat::from))
    }

    /// Dois computadores já pareados, com o primeiro em outro sistema.
    pub fn on(session: SessionKind) -> Self {
        let computers = kkvm_workbench::group(["Mesa", "Sala"], Limits::default());
        computers[A].0.desk.pretend(session);
        Self(computers.map(Seat::from))
    }

    /// Dois computadores que nunca se viram.
    pub fn strangers() -> Self {
        Self(["Mesa", "Sala"].map(|name| Computer::new(name).into()))
    }

    /// Uma volta em cada janela. Uma janela parada encerraria a sessão.
    pub fn turn(&mut self) {
        for seat in &mut self.0 {
            seat.window.turn();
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
        self.0[who].window.settle();
    }

    /// Espera o controle ligar e clica nele.
    pub fn click(&mut self, who: usize, name: &str) {
        self.until(name, |room| room[who].is_on(name) == Some(true));
        assert!(self.0[who].window.click(name));
    }

    /// Clica, se o controle ainda estiver ligado.
    pub fn click_now(&mut self, who: usize, name: &str) -> bool {
        self.0[who].window.click(name)
    }

    /// Troca o que está escrito em um campo.
    pub fn write(&mut self, who: usize, name: &str, text: &str) {
        self.until(name, |room| room[who].is_on(name) == Some(true));
        assert!(self.0[who].window.write(name, text));
    }

    /// Aperta e solta uma tecla com a janela na frente.
    pub fn key(&mut self, who: usize, key: Key) {
        self.0[who].window.key(key);
    }

    /// A janela ganha ou perde o foco.
    pub fn focus(&mut self, who: usize, focused: bool) {
        self.0[who].window.focus(focused);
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
