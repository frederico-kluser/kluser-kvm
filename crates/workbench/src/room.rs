//! Duas janelas do aplicativo, sem monitor, cada uma em um computador simulado, e o que duas pessoas fazem nelas.

use std::ops::{Deref, Index};
use std::time::{Duration, Instant};

use egui::{Key, Rect};
use kkvm_engine::Config;
use kkvm_platform::SessionKind;
use kkvm_session::Limits;

use crate::window::Window;
use crate::{Computer, EXIT, PATIENCE, group, press, release};

/// Quem começa controlando.
pub const A: usize = 0;
/// Quem começa recebendo.
pub const B: usize = 1;

/// Nomes dos dois computadores.
const NAMES: [&str; 2] = ["Mesa", "Sala"];

/// Um computador com o aplicativo aberto.
pub struct Seat {
    window: Window,
    /// O que há em volta da janela.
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
        let mut window = Window::open(config);
        assert!(window.click("Mais opções"));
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

    /// Dois computadores já pareados, com outros prazos.
    pub fn limited(limits: Limits) -> Self {
        Self(group(NAMES, limits).map(Seat::from))
    }

    /// Dois computadores já pareados, depois de mudar algo neles.
    pub fn with(change: impl FnOnce([&Computer; 2])) -> Self {
        let computers = group(NAMES, Limits::default());
        change([&computers[A].0, &computers[B].0]);
        Self(computers.map(Seat::from))
    }

    /// Dois computadores já pareados, com quem controla em outro sistema.
    pub fn on(session: SessionKind) -> Self {
        Self::with(|[a, _]| a.desk.pretend(session))
    }

    /// Dois computadores que nunca se viram.
    pub fn strangers() -> Self {
        Self(NAMES.map(|name| Computer::new(name).into()))
    }
}

/// O que se faz em uma janela de cada vez.
impl Room {
    /// Uma volta em cada janela. Uma janela parada encerraria a sessão.
    pub fn turn(&mut self) {
        for seat in &mut self.0 {
            seat.window.turn();
        }
    }

    /// Dá voltas até algo acontecer.
    pub fn until(&mut self, what: &str, mut test: impl FnMut(&Self) -> bool) {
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

    /// A janela muda de tamanho ou vai para um monitor com outra escala.
    pub fn resize(&mut self, who: usize, size: [f32; 2], scale: f32) {
        self.0[who].window.resize(size, scale);
    }
}

/// O que duas pessoas fazem para usar um computador pelo outro.
impl Room {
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

    /// `a` pede, e `b` vê o pedido.
    pub fn ask(&mut self, a: usize, b: usize) {
        self.meet(a, b);
        self.sees(a, "Pronto para receber");
        self.click(a, &format!("Controlar: {}", NAMES[b]));
        self.sees(b, &format!("{} quer usar este computador", NAMES[a]));
    }

    /// Do pedido até os dois conectados.
    pub fn connect(&mut self, a: usize, b: usize) {
        self.ask(a, b);
        self.click(b, "Permitir");
        self.sees(a, &format!("Conectado com {}", NAMES[b]));
        self.sees(b, &format!("{} vai usar este computador", NAMES[a]));
    }

    /// Do pedido até o seletor do sistema abrir em `b`, que permitiu também a imagem da tela.
    pub fn connect_with_image(&mut self, a: usize, b: usize) {
        self.click(a, "Pedir também a imagem da tela");
        self.ask(a, b);
        self.click(b, "Imagem da tela");
        self.click(b, "Permitir");
        self.sees(a, "Teclado, mouse e imagem da tela permitidos.");
        self.chooses(b);
    }

    /// O seletor do sistema abre em `who`.
    pub fn chooses(&mut self, who: usize) {
        self.until("o seletor", |room| room[who].computer.projector.is_asking());
    }

    /// Testa a tecla de saída.
    pub fn rehearse(&mut self, who: usize) {
        self.click(who, "Testar a tecla");
        self.sees(who, "Aperte e solte F8.");
        self[who].computer.desk.tap(EXIT);
        self.sees(who, "F8 funciona neste teclado.");
    }

    /// Começa, com a tecla já testada.
    pub fn start(&mut self, a: usize, b: usize) {
        self.click(a, "Começar a controlar");
        self.sees(a, &format!("Controlando {}", NAMES[b]));
        self.sees(b, &format!("{} está usando este computador", NAMES[a]));
    }

    /// Testa a tecla de saída e começa.
    pub fn begin(&mut self, a: usize, b: usize) {
        self.rehearse(a);
        self.start(a, b);
    }

    /// Uma tecla de `a` chega aos aplicativos de `b`, e só a eles.
    pub fn types(&mut self, a: usize, b: usize) {
        self[a].computer.desk.tap(crate::A);
        let mut seen = Vec::new();
        self.until("a tecla chegar", |room| {
            seen.extend(room[b].computer.desk.seen());
            seen.len() == 2
        });
        assert_eq!(seen, [press(crate::A), release(crate::A)]);
        assert_eq!(self[a].computer.desk.seen(), []);
    }

    /// Onde a tela de `b` aparece na janela de `a`, em pontos.
    pub fn picture(&self, a: usize, b: usize) -> Option<Rect> {
        self[a].place(&format!("Tela de {}", NAMES[b]))
    }
}
