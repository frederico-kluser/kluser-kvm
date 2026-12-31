//! Quanto da imagem a rede e este computador aguentam agora.
//!
//! Só contas, sem relógio próprio: o motor mede, e o codificador do sistema obedece. O teclado e o mouse vêm antes
//! da imagem. Quando algo aperta, ela perde primeiro bits, depois cadência, por fim tamanho, e para se nem a menor
//! der conta. Volta um degrau por vez, e espera mais depois de cada volta que não deu certo, para não ficar
//! subindo e descendo.
//!
//! Uma rede que encolhe de repente não espera por essas contas. Em um décimo de segundo a imagem enche a fila dela,
//! e as teclas se perdem ali. Por isso há também um freio: a imagem para até a fila acabar, e recomeça bem menor.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::{Quality, STILL};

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
/// A parte fixa da entrada não encolhe com a rede. Reserve até metade nas redes pequenas.
const INPUT: u32 = 300_000;
/// Perder um em dez pacotes no último segundo indica que uma fila curta já transbordou.
const LOST: u16 = 100;
const LOSS_WINDOW: Duration = Duration::from_secs(1);
/// Parte do que ela usaria, em centésimos, enquanto há uma fila na rede. Assim a fila acaba logo.
const DRAIN: u64 = 60;
/// A estimativa erra para mais, às vezes em um terço, e só a fila mostra isso. A taxa que formou uma fila vira um
/// limite, com este desconto, em centésimos.
const DISCOUNT: u64 = 90;
/// O limite cresce tantos centésimos por segundo, até encontrar outra fila ou deixar de fazer diferença.
const REGAIN: f64 = 0.03;
/// Uma estimativa tantas vezes maior do que o limite, em centésimos, não é erro: a rede melhorou.
const IMPROVED: u64 = 200;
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
/// Mas se agora há tantos centésimos da folga que enganou, a espera volta a ser a primeira.
const PROVEN: u64 = 150;
/// Uma tentativa deu certo se durou tantas vezes a espera que a precedeu.
const PROOF: u32 = 5;
/// Um aumento de taxa espera isto depois do último. Uma redução não espera.
const RAISE_EVERY: Duration = Duration::from_millis(500);
/// A estimativa só cresce até pouco mais do que se envia, então uma rede que melhorou não aparece nela sozinha. Sem
/// aperto por este tempo, vale a pena procurar mais.
const SEEK_EVERY: Duration = Duration::from_secs(5);
/// Tempo de uma procura.
const SEEK_FOR: Duration = Duration::from_secs(1);

/// Janela do menor valor recente. Cabem nela umas quatro medidas.
const RECENT: Duration = Duration::from_millis(200);
/// Janela do menor atraso da rede, que é o dela sem fila.
const LONG: Duration = Duration::from_secs(60);
/// Numa rede curta, uma fila de 25 ms já custa várias idas e voltas da entrada.
/// Reserve uma ida e volta e mais 15 ms para variação, no máximo 25 ms.
const QUEUED: Duration = Duration::from_millis(25);
const JITTER: Duration = Duration::from_millis(15);
fn queued(delay: Duration, base: Duration) -> bool {
    delay.saturating_sub(base) > QUEUED.min(base + JITTER)
}

/// Quem assiste junta 50 ms de notícias em cada resposta, e uma delas pode se perder.
/// Quando há banda, não confunda uma resposta perdida com uma fila da imagem.
const FLOODED: Duration = Duration::from_millis(120);
/// Uma fila menor também freia se durar mais de duas respostas de quem assiste.
const BUILDUP: Duration = Duration::from_millis(95);
const SUSTAINED: Duration = Duration::from_millis(125);
/// Uma fila que para de diminuir por este tempo, sem a imagem, não é dela: é de outro programa, ou o caminho ficou
/// mais longo.
const DRAINING: Duration = Duration::from_millis(500);
/// Uma ida e volta precisa ser menor do que a anterior por isto para mostrar que a fila diminui.
const NOISE: Duration = Duration::from_millis(5);
/// Uma fila que acaba em menos tempo do que isto foi só um tropeço, como os do Wi-Fi: a rede continua a mesma. Se
/// ela encolheu, a fila demora a acabar tanto quanto é longa.
const HICCUP: Duration = Duration::from_millis(100);
/// Outro tropeço antes disto não é tropeço.
const AGAIN: Duration = Duration::from_secs(5);
/// Depois de duas freadas próximas, dê tempo para a rede se estabilizar antes de sondá-la.
const CAUTION: Duration = Duration::from_secs(20);
/// Em quantas partes se divide a taxa de antes quando a rede encolhe. Errar para menos custa uns segundos de imagem
/// pior. Errar para mais custa outra freada.
const SHRUNK: u32 = 3;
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
    /// Há uma fila na rede. Nada mais sai até ela acabar, o que dura pouco.
    Hold,
    /// Nem a menor cabe. Quem assiste vê que a imagem parou, e o teclado continua.
    Pause,
}

/// Decide a qualidade da imagem a partir do que se mede em quem mostra.
pub struct Adaptation {
    step: usize,
    choice: Choice,
    chosen: Option<Instant>,
    /// A última subida, se não desceu depois.
    trial: Option<Trial>,
    /// O que as subidas a cada degrau ensinaram.
    past: [Past; STEPS.len()],
    budget: Option<u32>,
    /// O que uma fila ensinou que é demais.
    limit: Option<Limit>,
    is_queued: bool,
    /// Ida e volta mais nova.
    last: Duration,
    /// Quando saiu o quadro mais antigo de que ainda não há notícia.
    unheard: Option<Instant>,
    delay: Lowest,
    urgent: Lowest,
    base: Lowest,
    wait: Option<Wait>,
    lost: bool,
    /// Quando a imagem voltou de uma espera ou de uma pausa.
    resumed: Option<Instant>,
    restart: Option<u32>,
    /// Início do período sem sondas agressivas.
    cautious: Option<Instant>,
    /// Quando começou a última procura por mais.
    sought: Option<Instant>,
    age: Lowest,
    /// Captura do quadro que está saindo.
    leaving: Option<Instant>,
    refreshes: VecDeque<Instant>,
    tight: Since,
    pressed: Since,
    calm: Since,
    /// Tempo sem aperto no mesmo degrau, até medir de novo a banda.
    stuck: Since,
}

impl Default for Adaptation {
    /// Começa pela melhor imagem, até algo dizer que ela não cabe.
    fn default() -> Self {
        Self {
            step: 0,
            choice: Choice::Show(Quality::FULL),
            chosen: None,
            trial: None,
            past: [Past::default(); STEPS.len()],
            budget: None,
            limit: None,
            is_queued: false,
            last: Duration::ZERO,
            unheard: None,
            delay: Lowest::over(RECENT),
            urgent: Lowest::over(SUSTAINED),
            base: Lowest::over(LONG),
            wait: None,
            lost: false,
            resumed: None,
            restart: None,
            cautious: None,
            sought: None,
            // A tela parada só produz uma amostra a cada STILL. Se ela vencer entre dois
            // quadros, cada intervalo sem novidade apaga o tempo de aperto acumulado.
            // Menos que PRESSED, para um único quadro lento não custar um degrau.
            age: Lowest::over(STILL + RECENT),
            leaving: None,
            refreshes: VecDeque::with_capacity(REFRESHES.0),
            tight: Since::default(),
            pressed: Since::default(),
            calm: Since::default(),
            stuck: Since::default(),
        }
    }
}

/// O que se mede.
impl Adaptation {
    /// Bits por segundo que a rede parece aguentar. A perda de pacotes já está na conta.
    pub fn budget(&mut self, bits: u32) {
        // Até a medição recomeçar, a estimativa é a de antes de a rede encolher.
        if self.restart.is_none() {
            self.budget = Some(bits);
        }
    }

    /// Ida e volta até quem assiste, uma vez por medida nova. O teclado e o mouse passam pelas mesmas filas.
    pub fn delay(&mut self, now: Instant, delay: Duration) {
        self.last = delay;
        self.unheard = None;
        self.delay.add(now, delay);
        self.urgent.add(now, delay);
        self.base.add(now, delay);
        let base = self.base.get(now).unwrap_or(delay);
        let Some(wait) = &mut self.wait else {
            return;
        };
        if !queued(delay, base) {
            self.release(now);
        } else if delay + NOISE < wait.least {
            (wait.least, wait.seen) = (delay, now);
        } else if now.saturating_duration_since(wait.seen) >= DRAINING {
            self.base.clear();
            self.base.add(now, delay);
            self.release(now);
        }
    }

    /// Uma fila curta descarta os pacotes muito antes de o atraso subir.
    /// A medida inclui o último segundo, inclusive o que ocorreu antes da freada.
    pub fn loss(&mut self, now: Instant, permille: u16) {
        if matches!(self.choice, Choice::Show(_))
            && permille >= LOST
            && self
                .resumed
                .is_none_or(|at| now.saturating_duration_since(at) > LOSS_WINDOW)
        {
            self.lost = true;
        }
    }

    /// Um quadro começa a sair. `at` é quando ele foi capturado.
    pub fn leaves(&mut self, at: Instant) {
        self.leaving = Some(at);
    }

    /// O último pacote dele saiu.
    pub fn left(&mut self, now: Instant) {
        self.unheard.get_or_insert(now);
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

    fn cautious(&self, now: Instant) -> bool {
        self.cautious
            .is_some_and(|at| now.saturating_duration_since(at) < CAUTION)
    }

    /// Até quantos bits por segundo vale a pena procurar na rede: de vez em quando, o bastante para um degrau
    /// melhor, e no resto do tempo o que ela já mostrou que aguenta. Procurar é enviar mais por um instante, e o
    /// teclado espera na mesma fila.
    pub fn goal(&self, now: Instant) -> u32 {
        // Na pausa, o mesmo que no último degrau: é preciso provar mais do que ele usa.
        let better = match self.step.min(LAST).checked_sub(1) {
            Some(better) => part(STEPS[better].least, MARGIN),
            None => STEPS[0].most,
        };
        // Reverter as duas reservas de room. Arredondar para baixo pode deixar
        // o próprio teto da sonda abaixo do que basta para subir.
        let better =
            ((u64::from(better) * 100).div_ceil(SHARE) as u32).max(better + INPUT.min(better));
        let seeks = |at: Instant| now.saturating_duration_since(at) < SEEK_FOR;
        match self.choice {
            Choice::Hold => 0,
            _ if self.step == 0 => better,
            _ if self.step < LAST
                && self.cautious(now)
                && self.budget.is_some_and(|b| b < STEPS[0].least) =>
            {
                0
            }
            _ if self.sought.is_some_and(seeks) && !self.is_queued => {
                if self.step >= LAST
                    && (self.cautious(now) || self.budget.is_none_or(|b| b < STEPS[LAST - 1].least))
                {
                    better
                } else {
                    // Se a perda ou a tela parada baixaram a estimativa, medir só até o
                    // mínimo pode não mostrar a folga de que a subida precisa.
                    better.saturating_mul(2)
                }
            }
            _ => better.min(self.budget.unwrap_or(0)),
        }
    }

    /// O que se sabia da rede não vale mais: ela precisa ser medida de novo, a partir destes bits por segundo.
    pub fn restart(&mut self) -> Option<u32> {
        self.restart.take()
    }

    /// Refaz as contas. Devolve a escolha se ela mudou.
    pub fn decide(&mut self, now: Instant) -> Option<Choice> {
        if let Choice::Show(quality) = self.choice
            && (self.lost || self.is_flooded(now))
        {
            self.wait = Some(Wait {
                since: now,
                bitrate: quality.bitrate,
                // Se foi o silêncio que acionou a freada, a última medida
                // pode ser de antes da fila. Observe a partir da próxima.
                least: Duration::MAX,
                seen: now,
            });
            self.choice = Choice::Hold;
            return Some(self.choice);
        }
        if self.wait.is_some() {
            return None;
        }
        let room = self.room(now);
        let step = self.next_step(now, room);
        if step != self.step {
            self.enter(now, step, room);
        }
        // Depois de duas freadas próximas, antes de aumentar a taxa, suba
        // somente a resolução. Uma fila compartilhada ainda leva a entrada.
        let room = if step < LAST && self.cautious(now) && room < STEPS[0].least {
            room.min(STEPS[LAST].most)
        } else {
            room
        };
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

    /// Bits por segundo que a imagem pode usar.
    fn room(&mut self, now: Instant) -> u32 {
        let is_queued = match (self.delay.get(now), self.base.get(now)) {
            (Some(delay), Some(base)) => queued(delay, base),
            _ => false,
        };
        let was_queued = std::mem::replace(&mut self.is_queued, is_queued);
        let room = self.budget.map_or(Quality::FULL.bitrate, |b| {
            let share = part(b, SHARE);
            share.min(b.saturating_sub(INPUT).max(b / 2))
        });
        if is_queued {
            if let Choice::Show(quality) = self.choice
                && !was_queued
            {
                let bits = part(quality.bitrate, DISCOUNT);
                self.limit = Some(Limit { bits, at: now });
            }
        } else {
            let improved = |limit: &mut Limit| room >= part(limit.at(now), IMPROVED);
            self.limit.take_if(improved);
        }
        let room = self.limit.as_ref().map_or(room, |l| room.min(l.at(now)));
        if is_queued { part(room, DRAIN) } else { room }
    }

    /// Se a imagem encheu a rede. Um quadro de que não há notícia conta pelo que já demorou.
    fn is_flooded(&mut self, now: Instant) -> bool {
        let silence = self
            .unheard
            .map_or(Duration::ZERO, |at| now.saturating_duration_since(at));
        self.base.get(now).is_some_and(|base| {
            // Se já não cabe a imagem inteira, antecipe a freada pelo que
            // sobra do limite da fila após uma ida e volta. Um caminho
            // longo ou sem estimativa conserva os prazos comuns.
            let advance = if self.budget.is_some_and(|bits| bits < STEPS[0].least) {
                QUEUED.saturating_sub(base)
            } else {
                Duration::ZERO
            };
            // Duas freadas recentes na rede curta e já estamos no último
            // degrau. Não há como reduzir mais. Uma resposta com duas vezes
            // a fila tolerada já é motivo para parar. Não conte o silêncio
            // aqui, pois uma resposta a cada 50 ms é normal.
            let at_floor = self.step == LAST && base + JITTER < QUEUED && self.cautious(now);
            (at_floor && self.last > base + 2 * QUEUED)
                || self.last.max(silence) > base + (FLOODED - advance)
                || self
                    .urgent
                    .get(now)
                    .is_some_and(|d| d > base + (BUILDUP - advance))
        })
    }

    /// A fila acabou, ou não é da imagem.
    fn release(&mut self, now: Instant) {
        let Some(wait) = self.wait.take() else {
            return;
        };
        let again = |at: Instant| wait.since.saturating_duration_since(at) < AGAIN;
        let again = self.resumed.is_some_and(again);
        if self.step == LAST
            && again
            && wait.bitrate < 2 * STEPS[LAST].least
            && let Some(trial) = &mut self.trial
        {
            // Uma retomada que encheu a rede conta como tentativa, mesmo que a
            // estimativa de pouca imagem varie muito na pausa.
            trial.room = trial.room.max(4 * STEPS[LAST].least);
        }
        self.resumed = Some(now);
        if again {
            self.cautious = Some(now);
        }
        // Quem assiste pediu quadros novos enquanto nada chegava. A imagem já recomeça por um.
        self.refreshes.clear();
        self.forget();
        self.sought = None;
        if !std::mem::take(&mut self.lost)
            && !again
            && now.saturating_duration_since(wait.since) <= HICCUP
        {
            return;
        }
        let first = wait.bitrate / SHRUNK;
        let first = if self.step == LAST && !again {
            // O desconto para esvaziar a fila já foi aplicado à imagem mínima.
            // Na primeira freada, reserve um terço da estimativa pequena para a entrada.
            first.max(self.budget.unwrap_or(0).min(2 * INPUT) * 2 / 3)
        } else {
            first
        };
        self.measure_from(first);
        self.limit = Some(Limit {
            bits: first,
            at: now,
        });
        // A fila já provou que a rede encolheu: não é preciso esperar para descer.
        let fits = |step: &Step| part(first, SHARE) >= step.least;
        let step = STEPS.iter().position(fits).unwrap_or(PAUSED);
        if step > self.step {
            self.enter(now, step, first);
        }
    }

    /// Recomeça a medir a rede, a partir destes bits por segundo.
    fn measure_from(&mut self, bits: u32) {
        self.budget = Some(bits);
        self.restart = Some(bits);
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

    fn next_step(&mut self, now: Instant, room: u32) -> usize {
        // O melhor degrau que cabe com esta folga, em centésimos.
        let fit = |margin: u64| {
            let fits = |step: &Step| room >= part(step.least, margin);
            STEPS.iter().position(fits).unwrap_or(LAST)
        };
        let age = self.age(now);
        let late = STEPS
            .get(self.step)
            .is_some_and(|step| age > Duration::from_secs(1) * LATE / step.rate);
        let is_pressed = self.is_queued || late || self.is_broken(now);

        let tight = self.tight.track(now, fit(100) > self.step);
        let pressed = self.pressed.track(now, is_pressed);
        let has_room = fit(MARGIN) < self.step;
        let calm = self.calm.track(now, !is_pressed && has_room);
        let better = self.step.saturating_sub(1);
        let patience = self.past[better].patience(room);
        // Uma estimativa pode cruzar o limiar de subida e voltar a cair antes de
        // confirmar a folga. Só a subida de fato ou um aperto reiniciam a espera.
        let is_stuck = !is_pressed && self.step > 0;
        if self.stuck.track(now, is_stuck) >= Some(SEEK_EVERY) {
            self.stuck = Since::default();
            self.sought = Some(now);
        }
        if tight >= Some(BRIEF) {
            fit(100)
        } else if pressed >= Some(PRESSED) {
            let worst = if age > TOO_LATE { PAUSED } else { LAST };
            (self.step + 1).min(worst).max(self.step)
        } else if calm >= Some(patience) {
            better
        } else {
            self.step
        }
    }

    fn enter(&mut self, now: Instant, step: usize, room: u32) {
        let trial = self.trial.take();
        if step < self.step {
            let patience = self.past[step].patience(room);
            self.trial = Some(Trial {
                at: now,
                room,
                patience,
            });
            if self.step == PAUSED {
                // Na pausa quase nada passa, e a rede pareceria valer só esse pouco no primeiro sinal de fila.
                self.resumed = Some(now);
                let least = u64::from(STEPS[LAST].least) * 100 / SHARE;
                self.measure_from(self.budget.unwrap_or(0).max(least as u32));
            } else {
                // Sobrou folga, então este serviu.
                self.past[self.step] = Past::default();
                self.sought = Some(now);
            }
        } else if let Some(trial) = trial {
            self.sought = None;
            // Descer mais um degrau em seguida não ensina nada sobre ele.
            self.past[self.step].learn(now, &trial);
        }
        self.step = step;
        self.refreshes.clear();
        self.forget();
    }

    /// O que se mediu com a imagem de antes não diz nada sobre a nova.
    fn forget(&mut self) {
        self.age.clear();
        self.tight = Since::default();
        self.pressed = Since::default();
        self.calm = Since::default();
        self.stuck = Since::default();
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

/// Tantos centésimos de uma taxa.
fn part(bits: u32, hundredths: u64) -> u32 {
    (u64::from(bits) * hundredths / 100) as u32
}

/// Uma subida: quando, com que folga, e depois de quanta espera.
struct Trial {
    at: Instant,
    room: u32,
    patience: Duration,
}

/// O que as subidas a um degrau ensinaram.
#[derive(Clone, Copy)]
struct Past {
    /// A espera antes da próxima.
    patience: Duration,
    /// A maior folga que havia em uma que não deu certo.
    room: u32,
}

impl Default for Past {
    fn default() -> Self {
        Self {
            patience: PATIENCE,
            room: 0,
        }
    }
}

impl Past {
    /// A espera antes da próxima, com esta folga.
    fn patience(&self, room: u32) -> Duration {
        match room >= part(self.room, PROVEN) {
            true => PATIENCE,
            false => self.patience,
        }
    }

    /// Só uma subida que durou apaga a desconfiança.
    fn learn(&mut self, now: Instant, trial: &Trial) {
        if now.saturating_duration_since(trial.at) >= trial.patience * PROOF {
            *self = Self::default();
        } else {
            self.patience = (trial.patience * 2).min(MOST_PATIENCE);
            self.room = self.room.max(trial.room);
        }
    }
}

/// Uma taxa que cresce devagar desde um instante.
struct Limit {
    bits: u32,
    at: Instant,
}

impl Limit {
    fn at(&self, now: Instant) -> u32 {
        let grown = now.saturating_duration_since(self.at).as_secs_f64() * REGAIN;
        (f64::from(self.bits) * (1.0 + grown)) as u32
    }
}

/// A imagem espera a fila da rede acabar.
struct Wait {
    since: Instant,
    /// A taxa que encheu a rede.
    bitrate: u32,
    /// A menor ida e volta desde então, e quando ela foi vista.
    least: Duration,
    seen: Instant,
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
