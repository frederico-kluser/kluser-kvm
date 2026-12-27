//! Contas do ponteiro: parado em quem controla, acumulado e preso às telas em quem recebe.

use kkvm_platform::Monitor;
use std::time::Duration;

/// Ponto no espaço lógico global, com origem no canto superior esquerdo da tela principal.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Point {
    pub(crate) x: f64,
    pub(crate) y: f64,
}

/// Soma frações e devolve só a parte inteira.
#[derive(Debug, Default)]
pub(crate) struct Rest(f64);

impl Rest {
    pub(crate) fn take(&mut self, value: f64) -> i64 {
        self.0 += value;
        let whole = self.0.trunc();
        self.0 -= whole;
        whole as i64
    }
}

/// Mantém o cursor no lugar durante o controle.
///
/// `CGAssociateMouseAndMouseCursorPosition` só age para o aplicativo em primeiro plano, e o agente
/// nunca está nele. Aqui o movimento é engolido e, se mesmo assim o cursor andar, ele é recolocado.
/// O sistema soma cada reposicionamento ao delta seguinte; esse salto é descontado.
#[derive(Debug, Default)]
pub(crate) struct Hold {
    anchor: Option<Point>,
    /// Onde o cursor estava antes do movimento em andamento.
    before: Option<Point>,
    jump: Point,
}

impl Hold {
    /// Deslocamento feito pela pessoa, sem os saltos de reposicionamento.
    ///
    /// `at` é a posição que o evento daria ao cursor. No primeiro movimento, um salto que ninguém
    /// fez pode vir no delta, depois de um controle anterior, ou na posição, se quem controlava
    /// morreu. Vale o menor dos dois.
    pub(crate) fn travel(
        &mut self,
        delta: Point,
        at: Point,
        cursor: impl FnOnce() -> Option<Point>,
    ) -> Point {
        if self.anchor.is_some() {
            let jump = std::mem::take(&mut self.jump);
            return Point {
                x: delta.x - jump.x,
                y: delta.y - jump.y,
            };
        }
        self.before = cursor();
        self.before
            .map(|before| Point {
                x: at.x - before.x,
                y: at.y - before.y,
            })
            .filter(|step| step.x.hypot(step.y) < delta.x.hypot(delta.y))
            .unwrap_or(delta)
    }

    /// Depois de engolir um movimento: para onde devolver o cursor, se ele saiu do lugar.
    pub(crate) fn keep(&mut self, cursor: Point) -> Option<Point> {
        let anchor = *self.anchor.get_or_insert(self.before.unwrap_or(cursor));
        if (cursor.x - anchor.x).abs() < 1.0 && (cursor.y - anchor.y).abs() < 1.0 {
            return None;
        }
        self.jump.x += anchor.x - cursor.x;
        self.jump.y += anchor.y - cursor.y;
        Some(anchor)
    }

    /// Para de segurar. Devolve onde o cursor deve ficar, ou `None` se ele não estava preso.
    pub(crate) fn free(&mut self) -> Option<Point> {
        self.jump = Point::default();
        self.anchor.take()
    }
}

/// Menor passo depois do qual um ponto já está fora da tela.
const EDGE: f64 = 1.0 / 256.0;

fn contains(m: &Monitor, p: Point) -> bool {
    let (x, y) = (f64::from(m.x), f64::from(m.y));
    p.x >= x && p.y >= y && p.x < x + f64::from(m.width) && p.y < y + f64::from(m.height)
}

fn clamp(m: &Monitor, p: Point) -> Point {
    let along = |v: f64, origin: i32, size: u32| {
        let low = f64::from(origin);
        v.clamp(low, low + f64::from(size.max(1)) - EDGE)
    };
    Point {
        x: along(p.x, m.x, m.width),
        y: along(p.y, m.y, m.height),
    }
}

/// Ponto permitido mais próximo do que foi pedido. Fora de todas as telas, desliza na borda da tela
/// em que já estava, em vez de cair no vazio entre telas de alturas diferentes.
pub(crate) fn confine(monitors: &[Monitor], from: Point, to: Point) -> Point {
    if monitors.is_empty() || monitors.iter().any(|m| contains(m, to)) {
        return to;
    }
    if let Some(m) = monitors.iter().find(|m| contains(m, from)) {
        return clamp(m, to);
    }
    // A tela em que o ponteiro estava sumiu.
    monitors
        .iter()
        .map(|m| clamp(m, to))
        .min_by(|a, b| {
            let distance = |p: &Point| (p.x - to.x).hypot(p.y - to.y);
            distance(a).total_cmp(&distance(b))
        })
        .unwrap_or(to)
}

/// Posição em quem recebe, com fração.
#[derive(Debug, Default)]
pub(crate) struct Track {
    at: Point,
    moved: Option<Duration>,
}

impl Track {
    /// Sem movimento nosso há este tempo, vale onde o cursor realmente está: alguém pode ter usado
    /// o mouse daqui. Antes disso a leitura ainda pode ser a de um evento em trânsito.
    const SETTLE: Duration = Duration::from_millis(100);

    /// Posição atual. `cursor` só é consultado quando pode haver divergência.
    pub(crate) fn locate(
        &mut self,
        now: Duration,
        cursor: impl FnOnce() -> Option<Point>,
    ) -> Point {
        let settled = self
            .moved
            .is_none_or(|t| now.saturating_sub(t) >= Self::SETTLE);
        if settled
            && let Some(real) = cursor()
            && ((real.x - self.at.x).abs() >= 1.0 || (real.y - self.at.y).abs() >= 1.0)
        {
            self.at = real;
        }
        self.at
    }

    /// Registra a posição aplicada.
    pub(crate) fn arrive(&mut self, now: Duration, at: Point) {
        self.at = at;
        self.moved = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    fn monitor(x: i32, y: i32, width: u32, height: u32) -> Monitor {
        Monitor {
            index: 0,
            x,
            y,
            width,
            height,
            scale_milli: 1_000,
            primary: false,
        }
    }

    /// Como o sistema se comporta: a posição do mouse anda e para na borda, o cursor a segue ou não
    /// com o evento engolido, e cada reposicionamento aparece somado ao delta seguinte.
    struct Screen {
        cursor_moves: bool,
        cursor: Point,
        mouse: Point,
        pending: Point,
        hold: Hold,
    }

    impl Screen {
        fn new(cursor_moves: bool) -> Self {
            let start = p(1_900.0, 500.0);
            Self {
                cursor_moves,
                cursor: start,
                mouse: start,
                pending: Point::default(),
                hold: Hold::default(),
            }
        }

        fn place(&mut self, at: Point) {
            self.pending.x += at.x - self.mouse.x;
            self.pending.y += at.y - self.mouse.y;
            (self.cursor, self.mouse) = (at, at);
        }

        fn motion(&mut self, dx: f64, dy: f64) -> (f64, f64) {
            let pending = std::mem::take(&mut self.pending);
            self.mouse = p(
                (self.mouse.x + dx).clamp(0.0, 1_919.0),
                (self.mouse.y + dy).clamp(0.0, 1_079.0),
            );
            let cursor = self.cursor;
            let delta = p(dx + pending.x, dy + pending.y);
            let travel = self.hold.travel(delta, self.mouse, || Some(cursor));
            if self.cursor_moves {
                self.cursor = self.mouse;
            }
            if let Some(back) = self.hold.keep(self.cursor) {
                self.place(back);
            }
            (travel.x, travel.y)
        }

        fn run(&mut self, steps: &[(f64, f64)]) -> (f64, f64) {
            steps.iter().fold((0.0, 0.0), |sum, &(dx, dy)| {
                let step = self.motion(dx, dy);
                (sum.0 + step.0, sum.1 + step.1)
            })
        }
    }

    #[test]
    fn o_salto_do_reposicionamento_nao_vira_movimento() {
        let steps = vec![(10.0, 2.0); 40];
        for cursor_moves in [false, true] {
            let mut screen = Screen::new(cursor_moves);
            assert_eq!(screen.run(&steps), (400.0, 80.0), "{cursor_moves}");
            assert_eq!(screen.cursor, p(1_900.0, 500.0));
        }
    }

    #[test]
    fn controlar_de_novo_nao_herda_o_salto_da_volta() {
        let steps = vec![(-10.0, 2.0); 40];
        for cursor_moves in [false, true] {
            let mut screen = Screen::new(cursor_moves);
            screen.run(&steps);
            // Sair devolve o cursor, e ninguém mexe no mouse até o controle seguinte.
            let back = screen.hold.free().unwrap();
            screen.place(back);
            // Um salto do tamanho do próprio passo não se distingue dele.
            let (x, y) = screen.run(&steps);
            assert!(
                (x + 400.0).abs() <= 10.0 && (y - 80.0).abs() <= 2.0,
                "{x} {y}"
            );
        }
    }

    #[test]
    fn controlar_depois_de_uma_morte_nao_herda_a_distancia() {
        let mut screen = Screen::new(false);
        // Quem controlava morreu sem devolver o cursor: o mouse está longe dele.
        screen.mouse = p(40.0, 900.0);
        assert_eq!(screen.run(&[(3.0, 0.0); 5]), (15.0, 0.0));
    }

    #[test]
    fn contra_a_borda_o_deslocamento_continua() {
        let steps = vec![(60.0, 0.0); 30];
        for cursor_moves in [false, true] {
            let mut screen = Screen::new(cursor_moves);
            assert_eq!(
                screen.run(&steps[..1]),
                (19.0, 0.0),
                "só o primeiro é cortado"
            );
            assert_eq!(screen.run(&steps[1..]), (1_740.0, 0.0), "{cursor_moves}");
        }
    }

    #[test]
    fn soltar_devolve_a_ancora_uma_vez_e_esquece_o_salto() {
        let mut hold = Hold::default();
        assert_eq!(hold.free(), None);
        assert_eq!(hold.keep(p(5.0, 5.0)), None);
        assert_eq!(hold.keep(p(9.0, 5.0)), Some(p(5.0, 5.0)));
        assert_eq!(hold.free(), Some(p(5.0, 5.0)));
        assert_eq!(hold.free(), None);
        let (step, at) = (p(3.0, 0.0), p(8.0, 5.0));
        assert_eq!(hold.travel(step, at, || Some(p(5.0, 5.0))), step);
    }

    #[test]
    fn fracoes_nao_se_perdem() {
        let mut rest = Rest::default();
        let sum: i64 = (0..10).map(|_| rest.take(0.25)).sum();
        assert_eq!(sum, 2);
        assert_eq!(rest.take(-0.75), 0);
        assert_eq!(rest.take(-0.75), -1);
    }

    #[test]
    fn nao_cai_no_vazio_entre_telas_de_alturas_diferentes() {
        // A segunda tela é mais baixa e começa 300 pontos abaixo.
        let screens = [monitor(0, 0, 1_920, 1_080), monitor(1_920, 300, 1_280, 720)];
        let edge = 1_920.0 - EDGE;
        for to in [p(1_950.0, 100.0), p(2_400.0, 100.0), p(1_969.0, 1_050.0)] {
            assert_eq!(
                confine(&screens, p(1_900.0, 100.0), to),
                p(edge, to.y),
                "desliza na borda"
            );
        }
        let across = p(1_950.0, 500.0);
        assert_eq!(confine(&screens, p(1_900.0, 500.0), across), across);
        assert_eq!(
            confine(&screens, p(2_000.0, 310.0), p(2_010.0, 250.0)),
            p(2_010.0, 300.0)
        );
        assert_eq!(
            confine(&screens, p(10.0, 10.0), p(-50.0, -50.0)),
            p(0.0, 0.0)
        );
        assert_eq!(
            confine(&screens, p(3_190.0, 1_010.0), p(9_000.0, 9_000.0)),
            p(3_200.0 - EDGE, 1_020.0 - EDGE)
        );
    }

    #[test]
    fn origem_negativa_e_tela_que_sumiu() {
        let screens = [monitor(-1_280, -200, 1_280, 800), monitor(0, 0, 1_440, 900)];
        let left = p(-1_279.5, -199.5);
        assert_eq!(confine(&screens, p(0.0, 0.0), left), left);
        assert_eq!(
            confine(&screens, p(-1_279.0, 0.0), p(-1_400.0, 0.0)),
            p(-1_280.0, 0.0)
        );
        // Estava em uma tela que foi desligada: volta para a mais próxima.
        assert_eq!(
            confine(&screens, p(5_000.0, 100.0), p(5_010.0, 100.0)),
            p(1_440.0 - EDGE, 100.0)
        );
        assert_eq!(
            confine(&[], p(0.0, 0.0), p(7.0, 7.0)),
            p(7.0, 7.0),
            "sem telas conhecidas não há como prender"
        );
    }

    #[test]
    fn a_posicao_real_so_vale_depois_de_uma_pausa() {
        let ms = Duration::from_millis;
        let mut track = Track::default();
        assert_eq!(track.locate(ms(0), || Some(p(50.0, 60.0))), p(50.0, 60.0));
        track.arrive(ms(1), p(80.5, 60.0));
        // Evento em trânsito: a leitura atrasada não desfaz o que acabamos de aplicar.
        let stale = || -> Option<Point> { panic!("não deveria consultar") };
        assert_eq!(track.locate(ms(5), stale), p(80.5, 60.0));
        // Parado no mesmo lugar, a fração é mantida.
        assert_eq!(track.locate(ms(200), || Some(p(80.0, 60.0))), p(80.5, 60.0));
        // Alguém moveu o mouse daqui.
        assert_eq!(track.locate(ms(300), || Some(p(10.0, 10.0))), p(10.0, 10.0));
        assert_eq!(track.locate(ms(400), || None), p(10.0, 10.0));
    }
}
