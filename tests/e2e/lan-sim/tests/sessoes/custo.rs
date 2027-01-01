//! B6. Duas janelas e dois agentes, cada qual no seu processo. Só as mesas são simuladas.
use std::thread::sleep;
use std::time::{Duration, Instant};

use kkvm_lan_sim::{FromHands, FromWindow, Sample, ToHands, ToWindow, hear, say};

use super::{EXIT, Hands, PATIENCE, Side, find_by_address, pair};

/// Peça a medida aos dois painéis antes de aguardar qualquer
/// resposta. Assim uma parada no primeiro não esconde a causa no segundo.
fn panels(a: &mut Side, b: &mut Side) -> [Sample; 2] {
    for side in [&mut *a, &mut *b] {
        say(&mut side.asks, &ToWindow::Measure).expect("pedido ao painel");
    }
    let replies = [a, b].map(|side| hear(&mut side.answers));
    replies.map(|reply| match reply.expect("painel") {
        Some(FromWindow::Usage(usage)) => usage,
        _ => panic!("falta a medida do painel"),
    })
}

#[track_caller]
fn agent(hands: &Hands) -> Sample {
    say(&hands.asks, &ToHands::Measure).expect("pedido ao agente");
    match hands.answers.recv_timeout(PATIENCE) {
        Ok(FromHands::Usage(usage)) => usage,
        Ok(FromHands::Over { pressed, .. }) => {
            panic!("agente encerrou antes da medida, {pressed} itens pressionados")
        }
        Ok(_) => panic!("resposta fora de ordem na medida do agente"),
        Err(error) => panic!("falta a medida do agente, {error}"),
    }
}

pub(super) fn drive(hands: &Hands, seconds: u32) -> u32 {
    say(&hands.asks, &ToHands::Move(seconds)).expect("pedido de movimento");
    let limit = PATIENCE + Duration::from_secs(seconds.into());
    let Ok(FromHands::Late(late)) = hands.answers.recv_timeout(limit) else {
        panic!("o gerador não terminou a carga");
    };
    late
}

#[derive(Default)]
struct Counter {
    elapsed: Duration,
    process: Duration,
    caller: Duration,
}

impl Counter {
    fn add(&mut self, from: &Sample, to: &Sample) {
        self.elapsed += to.elapsed - from.elapsed;
        self.process += to.process - from.process;
        self.caller += to.caller - from.caller;
    }

    fn percent(&self, used: Duration) -> f64 {
        100.0 * used.as_secs_f64() / self.elapsed.as_secs_f64()
    }
}

#[derive(Default)]
struct Work {
    panel: Counter,
    agent: Counter,
}

impl Work {
    fn add(&mut self, from: &[Sample; 2], to: &[Sample; 2]) {
        self.panel.add(&from[0], &to[0]);
        self.agent.add(&from[1], &to[1]);
    }

    fn show(&self, label: &str) {
        // O painel inclui a interface. A thread geradora do agente pertence à
        // bancada, mas também mostramos o total bruto, com todas as threads.
        let panel = self.panel.percent(self.panel.process);
        let ui = self.panel.percent(self.panel.caller);
        let agent = self.agent.percent(self.agent.process);
        let load = self.agent.percent(self.agent.caller);
        println!(
            "{label}, painel {panel:.3}% (desenho {ui:.3}%), agente {agent:.3}% \
             (gerador {load:.3}%), total {:.3}%, sem gerador {:.3}%",
            panel + agent,
            panel + agent - load
        );
    }
}

#[derive(Default)]
struct Pair {
    here: Work,
    there: Work,
}

impl Pair {
    fn add(&mut self, from: &[[Sample; 2]; 2], to: &[[Sample; 2]; 2]) {
        self.here.add(&from[0], &to[0]);
        self.there.add(&from[1], &to[1]);
    }
}

fn run(trials: u32, warmup: u32, idle_seconds: u32, moving_seconds: u32, rest: fn(Duration)) {
    let mut idle = Pair::default();
    let mut active = Pair::default();
    let mut late = 0;
    for _ in 0..trials {
        let [mut a, mut b] = ["Mesa", "Sala"].map(Side::open);
        pair(&mut a, &mut b);
        a.click("Controlar");
        a.ask(ToWindow::Miss("Pronto para receber".into()));
        find_by_address(&mut a, &mut b, false);
        a.see("Pronto para receber");
        a.click("Controlar: Sala");
        b.see("Mesa quer usar este computador");
        b.click("Permitir");
        a.see("Teclado e mouse permitidos.");
        let (mut here, mut there) = (a.hands(), b.hands());
        a.click("Testar a tecla");
        a.see("Aperte e solte F8.");
        here.tap(EXIT);
        a.see("F8 funciona neste teclado.");
        a.click("Começar a controlar");
        a.see("Controlando Sala");
        b.see("Mesa está usando este computador");

        // A janela da bancada normalmente avança a cada 4 ms. Antes do
        // aquecimento, tiramos as duas desse modo de operação acelerado.
        panels(&mut a, &mut b);
        let mut read = || {
            let [first, second] = panels(&mut a, &mut b);
            [[first, agent(&here)], [second, agent(&there)]]
        };
        sleep(Duration::from_secs(warmup.into()));
        let start = read();
        rest(Duration::from_secs(idle_seconds.into()));
        idle.add(&start, &read());
        drive(&here, warmup);
        let start = read();
        late += drive(&here, moving_seconds);
        active.add(&start, &read());

        there.ask(ToHands::Check((warmup + moving_seconds) * 1_000));
        here.ask(ToHands::Check(0));
        here.tell(ToHands::Tap(EXIT));
        a.see("Você encerrou o controle.");
        b.see("Mesa encerrou o controle.");
        assert!(there.over().is_empty());
        here.over();
    }
    println!(
        "Sessões {trials}, {warmup} s descartados por fase, {idle_seconds} s em repouso, \
         {moving_seconds} s em movimento, \
         {} movimentos, {late} emissões atrasadas pelo menos 1 ms",
        trials * moving_seconds * 1_000
    );
    idle.here.show("Repouso em A");
    idle.there.show("Repouso em B");
    active.here.show("Movimento em A");
    active.there.show("Movimento em B");
}

#[test]
fn confere_os_contadores_dos_quatro_processos() {
    run(1, 0, 1, 1, sleep);
}

/// Amostra o agendamento da máquina de ensaio em um quinto processo, sem
/// mandar entrada, consultar as janelas ou acordar os agentes pelos pipes.
/// A medição de CPU usa a espera contínua, sem essa amostragem.
fn observe_host(duration: Duration) {
    // Na VM do macOS, mesmo o observador dormiu por mais de 100 ms ao
    // pedir 10 ms. Mantenha só ele executável, cedendo a vez aos demais.
    // Isso ocupa até uma CPU virtual e não serve para medir consumo.
    let hosted_mac = cfg!(target_os = "macos")
        && std::env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted");
    let end = Instant::now() + duration;
    let mut samples = 0;
    let mut delayed = 0;
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        let before = Instant::now();
        let interval = left.min(Duration::from_millis(10));
        if hosted_mac {
            while before.elapsed() < interval {
                std::thread::yield_now();
            }
        } else {
            sleep(interval);
        }
        samples += 1;
        if before.elapsed() >= Duration::from_millis(100) {
            delayed += 1;
        }
    }
    println!("Bancada, {samples} esperas de até 10 ms, {delayed} levaram pelo menos 100 ms");
}

/// Os agentes precisam conversar mesmo sem haver entrada. No macOS, o
/// primeiro movimento depois do repouso encontrava a sessão encerrada.
#[test]
#[ignore = "três minutos de repouso com os quatro processos simulados"]
fn controle_apos_tres_minutos_sem_entrada() {
    run(1, 0, 180, 1, observe_host);
}

#[test]
#[ignore = "25 minutos, executar sozinho com --release"]
fn custo_por_computador_a_mil_hz() {
    run(5, 30, 120, 120, sleep);
}
