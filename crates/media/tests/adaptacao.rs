//! A política que escolhe a qualidade da imagem, com medidas inventadas e tempo inventado.

use std::time::{Duration, Instant};

use kkvm_media::{Adaptation, Choice, Quality};

const MS: Duration = Duration::from_millis(1);
const SECOND: Duration = Duration::from_secs(1);
/// De quanto em quanto tempo o motor mede e decide.
const TICK: Duration = Duration::from_millis(100);
/// Ida e volta sem fila nenhuma.
const QUIET: Duration = Duration::from_millis(3);

/// Quem mostra uma tela, visto pela política.
struct Shower {
    policy: Adaptation,
    now: Instant,
    /// A última imagem escolhida. Uma freada não a muda.
    shape: Shape,
    /// Quando houve uma freada.
    holds: Vec<Instant>,
    /// Bits por segundo que a rede aguenta.
    budget: u32,
    /// Ida e volta do teclado e do mouse.
    delay: Duration,
    /// Quanto cada quadro demora da captura até sair.
    age: Duration,
    /// Quem assiste pede para recomeçar a cada medida.
    broken: bool,
}

impl Shower {
    fn new() -> Self {
        Self {
            policy: Adaptation::default(),
            now: Instant::now(),
            shape: FULL,
            holds: Vec::new(),
            budget: 20_000_000,
            delay: QUIET,
            age: 20 * MS,
            broken: false,
        }
    }

    /// Uma medida e uma decisão. Devolve a escolha, se mudou.
    fn tick(&mut self) -> Option<Choice> {
        self.now += TICK;
        self.policy.budget(self.budget);
        self.policy.delay(self.now, self.delay);
        if let Choice::Show(_) = self.policy.choice() {
            self.policy.leaves(self.now - self.age);
            self.policy.left(self.now);
        }
        if self.broken {
            self.policy.refreshed(self.now);
        }
        let choice = self.policy.decide(self.now);
        match choice {
            Some(Choice::Show(quality)) => self.shape = shape(quality),
            Some(Choice::Pause) => self.shape = None,
            Some(Choice::Hold) => self.holds.push(self.now),
            None => {}
        }
        choice
    }

    /// O mesmo por um tempo. Devolve cada mudança de cadência ou de tamanho, e quando.
    fn run(&mut self, time: Duration) -> Vec<(Duration, Shape)> {
        let start = self.now;
        let mut changes = Vec::new();
        while self.now - start < time {
            let before = self.shape;
            self.tick();
            if self.shape != before {
                changes.push((self.now - start, self.shape));
            }
        }
        changes
    }

    /// O mesmo, sem que nada mude.
    fn stays(&mut self, time: Duration) {
        let changes = self.run(time);
        assert!(changes.is_empty(), "{changes:?}");
    }

    fn quality(&self) -> Quality {
        match self.policy.choice() {
            Choice::Show(quality) => quality,
            other => panic!("{other:?}"),
        }
    }
}

/// Altura de uma tela de 16 por 9 e quadros por segundo. Nada, se pausada.
type Shape = Option<(u32, u32)>;

fn shape(quality: Quality) -> Shape {
    let height = (f64::from(quality.pixels) * 9.0 / 16.0).sqrt().round();
    Some((height as u32, quality.rate))
}

const FULL: Shape = Some((1_080, 60));
const HALF: Shape = Some((1_080, 30));
const SMALL: Shape = Some((900, 30));
const LEAST: Shape = Some((720, 30));

#[test]
fn comeca_inteira_e_sem_aperto_nao_muda() {
    let mut s = Shower::new();
    assert_eq!(s.policy.choice(), Choice::Show(Quality::FULL));
    s.stays(600 * SECOND);
    assert_eq!(s.quality(), Quality::FULL);
}

/// Sem nenhuma medida ainda, vale a melhor imagem.
#[test]
fn sem_medida_nao_inventa_aperto() {
    let mut policy = Adaptation::default();
    let now = Instant::now();
    for n in 0..100 {
        assert_eq!(policy.decide(now + TICK * n), None);
    }
}

#[test]
fn a_estimativa_da_rede_escolhe_o_degrau() {
    for (budget, expected) in [
        (20_000_000, FULL),
        (6_000_000, FULL),
        (4_000_000, HALF),
        (2_000_000, SMALL),
        (1_000_000, LEAST),
        // Uma estimativa sozinha nunca para a imagem: com a tela parada ela pode cair sem motivo.
        (10_000, LEAST),
    ] {
        let mut s = Shower::new();
        s.budget = budget;
        let changes = s.run(60 * SECOND);
        assert_eq!(s.shape, expected, "{budget}");
        assert!(changes.len() <= 1, "{budget}: {changes:?}");
        assert!(changes.iter().all(|(at, _)| *at < SECOND), "{changes:?}");
        // Sobra para o teclado, o mouse e o erro da estimativa.
        let bitrate = s.quality().bitrate;
        assert!(bitrate <= (budget * 9 / 10).max(250_000), "{bitrate}");
    }
}

/// O caso do plano: 20, 4, 1 e 20 Mbit/s.
#[test]
fn desce_logo_e_volta_aos_poucos() {
    let mut s = Shower::new();
    s.run(10 * SECOND);
    s.budget = 4_000_000;
    let changes = s.run(20 * SECOND);
    assert_eq!(changes.len(), 1);
    assert!(changes[0].0 <= 400 * MS, "{changes:?}");
    assert_eq!(changes[0].1, HALF);

    s.budget = 1_000_000;
    let changes = s.run(20 * SECOND);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].1, LEAST);

    s.budget = 20_000_000;
    let changes = s.run(60 * SECOND);
    let shapes: Vec<_> = changes.iter().map(|(_, shape)| *shape).collect();
    assert_eq!(shapes, [SMALL, HALF, FULL]);
    // Um degrau por vez, com um tempo de prova em cada.
    assert!(changes[0].0 >= 2 * SECOND);
    assert!(changes[2].0 <= 10 * SECOND, "{changes:?}");
}

/// Uma oscilação curta da estimativa, um pulso atrasado ou um quadro que demorou não mudam a imagem.
#[test]
fn um_valor_ruim_isolado_nao_custa_nada() {
    let mut s = Shower::new();
    for n in 1..6_000 {
        s.budget = if n % 10 == 0 { 1_000_000 } else { 20_000_000 };
        s.delay = match n {
            _ if n % 70 == 0 => QUIET + 300 * MS,
            _ if n % 7 == 0 => QUIET + 100 * MS,
            _ => QUIET,
        };
        s.age = if n % 5 == 0 { 400 * MS } else { 20 * MS };
        s.tick();
        assert_eq!(s.shape, FULL, "{n}");
        assert_eq!(s.policy.restart(), None, "{n}");
    }
}

/// A fila atrasa o teclado e o mouse: a imagem cede mesmo que a estimativa diga que cabe.
#[test]
fn com_fila_na_rede_a_imagem_cede() {
    let mut s = Shower::new();
    s.run(5 * SECOND);
    s.delay = QUIET + 60 * MS;
    let changes = s.run(10 * SECOND);
    let shapes: Vec<_> = changes.iter().map(|(_, shape)| *shape).collect();
    assert_eq!(shapes, [HALF, SMALL, LEAST]);
    // A menor continua: 60 ms de atraso incomodam, mas dá para trabalhar.
    assert_eq!(s.quality().bitrate, 2_000_000);
    s.stays(30 * SECOND);
    assert!(s.holds.is_empty());

    s.delay = QUIET;
    s.run(60 * SECOND);
    assert_eq!(s.shape, FULL);
}

/// Uma rede que encolhe enche em um décimo de segundo. A imagem para na mesma medida que mostra isso, espera a fila
/// acabar e recomeça bem menor, sem voltar a encher a rede.
#[test]
fn uma_rede_que_encolhe_freia_a_imagem() {
    let mut s = Shower::new();
    s.run(10 * SECOND);
    let wanted = s.policy.goal(s.now);
    assert!(wanted > Quality::FULL.bitrate, "{wanted}");

    for left in [180, 120, 60] {
        s.delay = QUIET + left * MS;
        s.tick();
        assert_eq!(s.policy.choice(), Choice::Hold, "{left}");
        // Procurar mais seria encher a rede de novo.
        assert_eq!(s.policy.goal(s.now), 0);
        assert_eq!(s.policy.restart(), None);
    }
    assert_eq!(s.holds.len(), 1);

    s.delay = QUIET;
    // A estimativa antiga ainda jura que cabe tudo.
    assert!(matches!(s.tick(), Some(Choice::Show(_))));
    assert_eq!(s.quality().bitrate, 3_400_000);
    assert_eq!(s.policy.restart(), Some(4_000_000));
    assert_eq!(s.policy.restart(), None);
    // Por um segundo, só o que ela já usa.
    assert_eq!(s.policy.goal(s.now), 4_000_000);
    s.budget = 4_000_000;
    s.run(2 * SECOND);
    assert!(s.policy.goal(s.now) > 5_000_000);
    assert_eq!(s.shape, HALF);
}

/// O Wi-Fi vive tropeçando. Uma fila que some logo não diz nada sobre a rede. Duas seguidas dizem.
#[test]
fn um_tropeco_nao_custa_nada_e_dois_custam() {
    let mut s = Shower::new();
    s.run(10 * SECOND);
    for (wait, expected) in [(10, FULL), (1, HALF)] {
        s.run(wait * SECOND);
        s.delay = QUIET + 150 * MS;
        assert_eq!(s.tick(), Some(Choice::Hold));
        s.delay = QUIET;
        assert!(matches!(s.tick(), Some(Choice::Show(_))));
        if expected == HALF {
            s.budget = s.policy.restart().expect("mede de novo");
            assert_eq!(s.budget, 4_000_000);
        }
        assert_eq!(s.policy.restart(), None);
        s.run(SECOND);
        assert_eq!(s.shape, expected);
    }
}

/// Se nada volta, a notícia do atraso também não. O silêncio conta pelo que já durou.
#[test]
fn sem_noticia_dos_quadros_a_imagem_para() {
    let mut s = Shower::new();
    s.run(5 * SECOND);
    let start = s.now;
    let held = (1..)
        .map(|n| start + n * 10 * MS)
        .find(|now| {
            s.policy.left(*now);
            s.policy.decide(*now) == Some(Choice::Hold)
        })
        .map(|now| now - start);
    assert!(
        held.is_some_and(|t| (120 * MS..150 * MS).contains(&t)),
        "{held:?}"
    );
    // E só uma notícia a traz de volta.
    for n in 1..1_000 {
        assert_eq!(s.policy.decide(start + SECOND + n * MS), None);
    }
    s.now = start + 2 * SECOND;
    assert!(matches!(s.tick(), Some(Choice::Show(_))));
}

/// Quando ninguém mais envia nada e o atraso continua, a fila é de outro programa. Esperar não adianta.
#[test]
fn uma_fila_alheia_nao_para_a_imagem_para_sempre() {
    let mut s = Shower::new();
    s.run(5 * SECOND);
    s.delay = QUIET + 200 * MS;
    let start = s.now;
    while !matches!(s.tick(), Some(Choice::Show(_))) {
        assert!(s.now - start < SECOND);
    }
    assert!(s.now - start >= 500 * MS);
    s.run(60 * SECOND);
    assert_eq!(s.holds.len(), 1);
    assert_eq!(s.shape, FULL);
}

/// Se nem a menor imagem cabe, ela para, e quem assiste fica sabendo. Depois tenta de novo, cada vez mais raramente.
#[test]
fn uma_rede_que_quase_nada_leva_para_a_imagem() {
    let mut s = Shower::new();
    s.run(5 * SECOND);
    let (mut queue, mut shown) = (Duration::ZERO, Duration::ZERO);
    let (mut news, start) = (0, s.now);
    while s.now - start < 600 * SECOND {
        // Qualquer imagem enche esta rede em um décimo de segundo.
        let shows = matches!(s.policy.choice(), Choice::Show(_));
        queue = match shows {
            true => 200 * MS,
            false => queue.saturating_sub(TICK),
        };
        shown += if shows { TICK } else { Duration::ZERO };
        s.delay = QUIET + queue;
        let before = s.shape;
        s.tick();
        s.budget = s.policy.restart().unwrap_or(s.budget);
        news += u32::from(s.shape != before);
    }
    assert!(shown < 3 * SECOND, "{shown:?} de imagem em dez minutos");
    assert!((2..30).contains(&news), "{news} mudanças em dez minutos");
}

/// Um atraso que já existia sem a imagem é da distância, e não de uma fila.
#[test]
fn a_distancia_nao_e_aperto() {
    let mut s = Shower::new();
    s.delay = 180 * MS;
    s.stays(120 * SECOND);
    assert_eq!(s.quality(), Quality::FULL);
}

/// Uma rota nova, mais longa, parece uma fila até a janela esquecer a antiga. Depois disso a imagem volta.
#[test]
fn uma_rota_mais_longa_e_aceita_com_o_tempo() {
    let mut s = Shower::new();
    s.run(5 * SECOND);
    s.delay = QUIET + 80 * MS;
    s.run(50 * SECOND);
    assert_eq!(s.shape, LEAST);
    s.run(300 * SECOND);
    assert_eq!(s.shape, FULL);
}

/// Um codificador que não acompanha também é um aperto, sem que a rede tenha nada com isso.
#[test]
fn quadros_velhos_pedem_menos_do_codificador() {
    let mut s = Shower::new();
    s.age = 100 * MS;
    let changes = s.run(20 * SECOND);
    // A 30 quadros por segundo, a mesma demora cabe em quatro intervalos.
    assert_eq!(s.shape, HALF, "{changes:?}");
    s.age = 700 * MS;
    s.run(5 * SECOND);
    assert_eq!(s.shape, None);
}

/// Um quadro que nunca termina de sair conta pelo que já demorou.
#[test]
fn um_quadro_preso_tambem_conta() {
    let mut policy = Adaptation::default();
    let start = Instant::now();
    policy.leaves(start);
    let mut at = Duration::ZERO;
    while policy.choice() != Choice::Pause {
        at += TICK;
        policy.delay(start + at, QUIET);
        policy.decide(start + at);
        // O quadro continua preso, mesmo depois de cada degrau.
        policy.leaves(start);
        assert!(at < 5 * SECOND, "{:?}", policy.choice());
    }
}

/// Quem assiste vive pedindo para recomeçar: os quadros se perdem, ou ele não dá conta deles.
#[test]
fn pedidos_repetidos_de_quadro_novo_tambem_apertam() {
    let mut s = Shower::new();
    s.run(5 * SECOND);
    // Um pedido isolado é uma perda qualquer.
    s.broken = true;
    s.tick();
    s.broken = false;
    s.stays(10 * SECOND);

    s.broken = true;
    s.run(10 * SECOND);
    assert_eq!(s.shape, LEAST);
    s.broken = false;
    s.run(60 * SECOND);
    assert_eq!(s.shape, FULL);
}

/// Se o degrau de cima não se sustenta, as tentativas ficam cada vez mais raras.
#[test]
fn uma_subida_que_nao_da_certo_espera_mais_da_proxima_vez() {
    let mut s = Shower::new();
    s.run(5 * SECOND);
    let mut ups = Vec::new();
    let start = s.now;
    while s.now - start < 1_800 * SECOND {
        // A rede só aguenta 30 quadros por segundo, e a estimativa jura que aguenta 60.
        s.delay = match s.shape {
            FULL => QUIET + 60 * MS,
            _ => QUIET,
        };
        let before = s.shape;
        s.tick();
        if (before, s.shape) == (HALF, FULL) {
            ups.push(s.now - start);
        }
    }
    let waits: Vec<_> = ups.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(waits.is_sorted_by(|a, b| *b + 2 * TICK >= *a), "{waits:?}");
    assert!((5..=14).contains(&ups.len()), "{ups:?}");
    assert!(waits.last().is_some_and(|w| *w >= 250 * SECOND), "{waits:?}");
}

/// O mesmo quando cada tentativa custa dois degraus.
#[test]
fn uma_queda_de_dois_degraus_nao_apaga_a_desconfianca() {
    let mut s = Shower::new();
    s.run(5 * SECOND);
    let (mut changes, mut bad) = (0, 0);
    for _ in 0..12_000 {
        // Depois de cada tentativa, a rede leva dois segundos para se recuperar.
        bad = if s.shape == FULL { 20 } else { bad - 1 };
        s.delay = if bad > 0 { QUIET + 60 * MS } else { QUIET };
        let before = s.shape;
        s.tick();
        changes += u32::from(s.shape != before);
    }
    assert!(changes < 60, "{changes} em vinte minutos");
}

/// Depois de uma subida que deu certo, um aperto novo não herda a desconfiança do antigo.
#[test]
fn uma_subida_que_dura_apaga_o_passado() {
    let mut s = Shower::new();
    for _ in 0..4 {
        s.budget = 4_000_000;
        s.run(5 * SECOND);
        assert_eq!(s.shape, HALF);
        s.budget = 20_000_000;
        let changes = s.run(120 * SECOND);
        assert_eq!(changes.len(), 1, "{changes:?}");
        assert!(changes[0].0 <= 3 * SECOND, "{changes:?}");
    }
}

/// O codificador não é incomodado por diferenças que ninguém vê. Uma redução é imediata, e um aumento espera.
#[test]
fn a_taxa_acompanha_a_rede_sem_tremer() {
    let mut s = Shower::new();
    s.budget = 10_000_000;
    s.run(5 * SECOND);
    let before = s.quality().bitrate;
    assert_eq!(before, 8_500_000);
    for n in 0..100 {
        s.budget = 10_000_000 + (n % 3) * 200_000;
        assert_eq!(s.tick(), None);
    }
    s.budget = 8_000_000;
    assert!(s.tick().is_some());
    assert_eq!(s.quality().bitrate, 6_800_000);
    s.budget = 12_000_000;
    let first = (1..).find(|_| s.tick().is_some());
    assert!(first.is_some_and(|n| (4..=5).contains(&n)), "{first:?}");
    assert_eq!(s.quality().bitrate, 10_200_000);
}
