//! Quanto da imagem a rede e este computador aguentam agora.
//!
//! Só contas, sem relógio próprio: o motor mede, e o codificador do sistema obedece. O teclado e o mouse vêm antes
//! da imagem. Quando algo aperta, ela perde primeiro bits, depois cadência, por fim tamanho, e para se nem a menor
//! der conta. Volta um degrau por vez, e espera mais depois de cada volta que não deu certo, para não ficar
//! subindo e descendo.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::Quality;

/// Uma cadência e um tamanho, com as taxas em que valem a pena, em bits por segundo.
struct Step {
    rate: u32,
    pixels: u32,
    least: u32,
    most: u32,
}

/// Do melhor ao pior. Em uma tela de computador, ler vale mais do que ver movimento liso, então a cadência cai antes
/// do tamanho. O maior valor de cada degrau também encolhe: descer alivia a rede mesmo se a estimativa dela não
/// mudou.
const STEPS: [Step; 4] = [
    Step {
        rate: 60,
        pixels: 1_920 * 1_080,
        least: 5_000_000,
        most: 12_000_000,
    },
    Step {
        rate: 30,
        pixels: 1_920 * 1_080,
        least: 2_500_000,
        most: 6_000_000,
    },
    Step {
        rate: 30,
        pixels: 1_600 * 900,
        least: 1_300_000,
        most: 3_500_000,
    },
    Step {
        rate: 30,
        pixels: 1_280 * 720,
        least: 250_000,
        most: 2_000_000,
    },
];
const LAST: usize = STEPS.len() - 1;
/// Depois do último degrau, nenhuma imagem.
const PAUSED: usize = STEPS.len();

/// Parte da estimativa que a imagem usa, em centésimos. O resto é do teclado, do mouse e do erro da estimativa.
const SHARE: u64 = 85;
/// A parte dela enquanto há uma fila na rede, para a fila acabar logo.
const SHARE_QUEUED: u64 = 50;
/// Folga que a rede precisa ter para um degrau melhor, em centésimos do mínimo dele.
const MARGIN: u64 = 125;

/// Uma estimativa baixa por menos tempo do que isto é só uma oscilação.
const BRIEF: Duration = Duration::from_millis(250);
/// Um aperto precisa durar isto para custar um degrau, e o degrau tem este tempo para fazer efeito. É mais do que
/// [`RECENT`]: um valor alto isolado não basta.
const PRESSED: Duration = Duration::from_millis(600);
/// Tempo sem aperto antes de tentar um degrau melhor. Dobra a cada tentativa que não deu certo.
const PATIENCE: Duration = Duration::from_secs(2);
const MOST_PATIENCE: Duration = Duration::from_secs(300);
/// Uma tentativa deu certo se durou tantas vezes a espera que a precedeu.
const PROOF: u32 = 5;
/// Um aumento de taxa espera isto depois do último. Uma redução não espera.
const RAISE_EVERY: Duration = Duration::from_millis(500);

/// Janela do menor valor recente.
const RECENT: Duration = Duration::from_millis(500);
/// Janela do menor atraso da rede, que é o dela sem fila.
const LONG: Duration = Duration::from_secs(60);
/// Atraso a mais que indica uma fila.
const QUEUED: Duration = Duration::from_millis(25);
/// Com uma fila destas nem a menor imagem continua. Sem notícia por meio segundo, o controle acabaria.
const CHOKED: Duration = Duration::from_millis(120);
/// Idade de um quadro ao terminar de sair, em intervalos entre quadros, que mostra que algo não acompanha.
const LATE: u32 = 4;
/// Idade com que nem a menor imagem serve: quem assiste agiria sobre o passado.
const TOO_LATE: Duration = Duration::from_millis(500);
/// Pedidos de quadro novo, neste tempo, que indicam perda sem conserto ou um decodificador que não acompanha.
const REFRESHES: (usize, Duration) = (3, Duration::from_secs(3));

/// O que fazer com a imagem.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// Continuar, assim.
    Show(Quality),
    /// Nem a menor cabe. Quem assiste vê que a imagem parou, e o teclado continua.
    Pause,
}

/// Decide a qualidade da imagem a partir do que se mede em quem mostra.
pub struct Adaptation {
    step: usize,
    choice: Choice,
    chosen: Option<Instant>,
    /// Quando subiu pela última vez, se não desceu depois.
    trial: Option<Instant>,
    patience: Duration,
    budget: Option<u32>,
    delay: Lowest,
    base: Lowest,
    age: Lowest,
    /// Captura do quadro que está saindo.
    leaving: Option<Instant>,
    refreshes: VecDeque<Instant>,
    tight: Since,
    pressed: Since,
    calm: Since,
}

impl Default for Adaptation {
    /// Começa pela melhor imagem, até algo dizer que ela não cabe.
    fn default() -> Self {
        Self {
            step: 0,
            choice: Choice::Show(Quality::FULL),
            chosen: None,
            trial: None,
            patience: PATIENCE,
            budget: None,
            delay: Lowest::over(RECENT),
            base: Lowest::over(LONG),
            age: Lowest::over(RECENT),
            leaving: None,
            refreshes: VecDeque::with_capacity(REFRESHES.0),
            tight: Since::default(),
            pressed: Since::default(),
            calm: Since::default(),
        }
    }
}

/// O que se mede.
impl Adaptation {
    /// Bits por segundo que a rede parece aguentar. A perda de pacotes já está na conta.
    pub fn budget(&mut self, bits: u32) {
        self.budget = Some(bits);
    }

    /// Ida e volta do teclado e do mouse, que passam pela mesma rede.
    pub fn delay(&mut self, now: Instant, delay: Duration) {
        self.delay.add(now, delay);
        self.base.add(now, delay);
    }

    /// Um quadro começa a sair. `at` é quando ele foi capturado.
    pub fn leaves(&mut self, at: Instant) {
        self.leaving = Some(at);
    }

    /// O último pacote dele saiu.
    pub fn left(&mut self, now: Instant) {
        if let Some(at) = self.leaving.take() {
            self.age.add(now, now.saturating_duration_since(at));
        }
    }

    /// Quem assiste pediu um quadro que se decodifique sozinho.
    pub fn refreshed(&mut self, now: Instant) {
        if self.refreshes.len() == REFRESHES.0 {
            self.refreshes.pop_front();
        }
        self.refreshes.push_back(now);
    }
}

/// O que se decide.
impl Adaptation {
    /// O que vale agora.
    pub fn choice(&self) -> Choice {
        self.choice
    }

    /// Refaz as contas. Devolve a escolha se ela mudou.
    pub fn decide(&mut self, now: Instant) -> Option<Choice> {
        let queue = self.queue(now);
        let share = if queue > QUEUED { SHARE_QUEUED } else { SHARE };
        let room = self.budget.map_or(Quality::FULL.bitrate, |b| {
            (u64::from(b) * share / 100) as u32
        });
        let step = self.next_step(now, room, queue);
        if step != self.step {
            self.enter(now, step);
        }
        let choice = STEPS.get(step).map_or(Choice::Pause, |step| {
            Choice::Show(Quality {
                bitrate: room.clamp(STEPS[LAST].least, step.most),
                rate: step.rate,
                pixels: step.pixels,
            })
        });
        if !self.is_news(now, choice) {
            return None;
        }
        self.choice = choice;
        self.chosen = Some(now);
        Some(choice)
    }

    /// Quanto o teclado e o mouse esperam a mais do que esperariam sem fila na rede.
    fn queue(&mut self, now: Instant) -> Duration {
        let [delay, base] = [&mut self.delay, &mut self.base].map(|d| d.get(now));
        delay
            .unwrap_or_default()
            .saturating_sub(base.unwrap_or_default())
    }

    /// Idade com que os quadros saem. Um que ainda não acabou de sair conta pelo que já demorou.
    fn age(&mut self, now: Instant) -> Duration {
        let leaving = self.leaving.map(|at| now.saturating_duration_since(at));
        self.age.get(now).max(leaving).unwrap_or_default()
    }

    /// Se quem assiste vive pedindo para recomeçar.
    fn is_broken(&self, now: Instant) -> bool {
        let first = self.refreshes.front();
        self.refreshes.len() == REFRESHES.0
            && first.is_some_and(|at| now.saturating_duration_since(*at) < REFRESHES.1)
    }

    fn next_step(&mut self, now: Instant, room: u32, queue: Duration) -> usize {
        // O melhor degrau que cabe com esta folga, em centésimos.
        let fit = |margin: u64| {
            let fits = |step: &Step| u64::from(room) * 100 >= u64::from(step.least) * margin;
            STEPS.iter().position(fits).unwrap_or(LAST)
        };
        let age = self.age(now);
        let late = STEPS
            .get(self.step)
            .is_some_and(|step| age > Duration::from_secs(1) * LATE / step.rate);
        let is_pressed = queue > QUEUED || late || self.is_broken(now);

        let tight = self.tight.track(now, fit(100) > self.step);
        let pressed = self.pressed.track(now, is_pressed);
        let better = !is_pressed && fit(MARGIN) < self.step;
        let calm = self.calm.track(now, better);
        if tight >= Some(BRIEF) {
            fit(100)
        } else if pressed >= Some(PRESSED) {
            let worst = match queue > CHOKED || age > TOO_LATE {
                true => PAUSED,
                false => LAST,
            };
            (self.step + 1).min(worst).max(self.step)
        } else if calm >= Some(self.patience) {
            self.step - 1
        } else {
            self.step
        }
    }

    fn enter(&mut self, now: Instant, step: usize) {
        if step < self.step {
            self.trial = Some(now);
        } else if let Some(at) = self.trial.take() {
            // Só uma subida que durou apaga a desconfiança. Descer mais um degrau em seguida não apaga.
            let lasted = now.saturating_duration_since(at);
            self.patience = match lasted < self.patience * PROOF {
                true => (self.patience * 2).min(MOST_PATIENCE),
                false => PATIENCE,
            };
        }
        self.step = step;
        // O que se mediu com a imagem de antes não diz nada sobre a nova.
        self.age.clear();
        self.refreshes.clear();
        self.tight = Since::default();
        self.pressed = Since::default();
        self.calm = Since::default();
    }

    /// Se vale a pena incomodar o codificador.
    fn is_news(&self, now: Instant, choice: Choice) -> bool {
        let (Choice::Show(old), Choice::Show(new)) = (self.choice, choice) else {
            return self.choice != choice;
        };
        if (old.rate, old.pixels) != (new.rate, new.pixels) {
            return true;
        }
        let [old, new] = [old.bitrate, new.bitrate].map(u64::from);
        let waited = self
            .chosen
            .is_none_or(|at| now.saturating_duration_since(at) >= RAISE_EVERY);
        new * 100 < old * 95 || (new * 100 > old * 110 && waited)
    }
}

/// O menor valor de uma janela de tempo. Um valor alto isolado não aparece nele: só uma demora que não passa.
struct Lowest {
    window: Duration,
    /// Do mais antigo ao mais novo, e do menor ao maior.
    seen: VecDeque<(Instant, Duration)>,
}

impl Lowest {
    fn over(window: Duration) -> Self {
        Self {
            window,
            seen: VecDeque::new(),
        }
    }

    fn add(&mut self, now: Instant, value: Duration) {
        while self.seen.back().is_some_and(|(_, last)| *last >= value) {
            self.seen.pop_back();
        }
        self.seen.push_back((now, value));
    }

    fn get(&mut self, now: Instant) -> Option<Duration> {
        let old = |at: Instant| now.saturating_duration_since(at) > self.window;
        while self.seen.front().is_some_and(|(at, _)| old(*at)) {
            self.seen.pop_front();
        }
        self.seen.front().map(|(_, value)| *value)
    }

    fn clear(&mut self) {
        self.seen.clear();
    }
}

/// Desde quando algo é verdade, sem interrupção.
#[derive(Default)]
struct Since(Option<Instant>);

impl Since {
    /// Há quanto tempo é verdade, ou `None` se não é.
    fn track(&mut self, now: Instant, holds: bool) -> Option<Duration> {
        self.0 = holds.then(|| self.0.unwrap_or(now));
        self.0.map(|since| now.saturating_duration_since(since))
    }
}
