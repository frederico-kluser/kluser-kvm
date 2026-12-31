//! Três computadores que se revezam: em cada sessão um controla, outro recebe e o terceiro só está por perto.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{BufReader, ErrorKind};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use kkvm_lan_sim::{BENCH, Edge, FromHands, FromWindow, ToHands, ToWindow, hear, say, script};

#[cfg(target_os = "linux")]
#[path = "sessoes/mesas.rs"]
mod mesas;

#[path = "sessoes/custo.rs"]
mod custo;

#[cfg(unix)]
#[path = "sessoes/rede.rs"]
mod rede;

/// F8, a tecla de saída.
const EXIT: u16 = 0x41;
/// Mais do que a janela espera, para a queixa vir dela, com o que estava escrito.
const PATIENCE: Duration = Duration::from_secs(40);

/// Um computador: a janela e quem está diante dela.
struct Side {
    name: &'static str,
    child: Child,
    asks: ChildStdin,
    answers: BufReader<ChildStdout>,
    processes: Receiver<Hands>,
}

/// Teclado, mouse e aplicativos enquanto um processo de entrada vive.
struct Hands {
    asks: TcpStream,
    answers: Receiver<FromHands>,
}

impl Side {
    fn bench() -> (std::net::SocketAddr, Receiver<Hands>) {
        let bench = TcpListener::bind(("127.0.0.1", 0)).expect("bancada");
        let address = bench.local_addr().expect("endereço");
        let (send, processes) = channel();
        std::thread::spawn(move || {
            for process in bench.incoming().flatten() {
                if send.send(Hands::new(process)).is_err() {
                    return;
                }
            }
        });
        (address, processes)
    }

    fn open(name: &'static str) -> Self {
        let (address, processes) = Self::bench();
        let mut command = Command::new(env!("CARGO_BIN_EXE_lan-sim-janela"));
        command
            .args([name, env!("CARGO_BIN_EXE_lan-sim-agente")])
            .env(BENCH, address.to_string());
        Self::launch(name, command, processes)
    }

    fn launch(name: &'static str, mut command: Command, processes: Receiver<Hands>) -> Self {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("janela");
        Self {
            name,
            asks: child.stdin.take().expect("entrada"),
            answers: BufReader::new(child.stdout.take().expect("saída")),
            child,
            processes,
        }
    }

    #[track_caller]
    fn ask(&mut self, ask: ToWindow) -> Vec<String> {
        say(&self.asks, &ask).expect("janela");
        match hear(&mut self.answers).expect("janela") {
            Some(FromWindow::Done) => Vec::new(),
            Some(FromWindow::Texts(texts)) => texts,
            Some(FromWindow::Late(texts)) => panic!("prazo da janela, {} elementos", texts.len()),
            Some(FromWindow::Usage(_)) => panic!("medição não solicitada"),
            None => panic!("a janela fechou"),
        }
    }

    #[track_caller]
    fn see(&mut self, text: impl Into<String>) {
        self.ask(ToWindow::See(text.into()));
    }

    #[track_caller]
    fn click(&mut self, name: impl Into<String>) {
        self.ask(ToWindow::Click(name.into()));
    }

    fn shows(&mut self, text: &str) -> bool {
        self.ask(ToWindow::Read).iter().any(|t| t.contains(text))
    }

    /// O processo de entrada mais recente. O anterior é o do diagnóstico ou o da outra sessão.
    fn hands(&mut self) -> Hands {
        let mut last = self
            .processes
            .recv_timeout(PATIENCE)
            .expect("processo de entrada");
        while let Ok(newer) = self.processes.try_recv() {
            last = newer;
        }
        last
    }

    /// Fecha o aviso de como a sessão terminou.
    fn acknowledge(&mut self) {
        self.click("Fechar");
        self.ask(ToWindow::Miss("Fechar".into()));
    }
}

impl Drop for Side {
    fn drop(&mut self) {
        // Só as janelas que este ensaio abriu.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Hands {
    /// O processo termina quando a bancada ouve a última mensagem dele, e por isso há sempre alguém ouvindo.
    fn new(process: TcpStream) -> Self {
        let mut input = BufReader::new(process.try_clone().expect("conversa"));
        let (send, answers) = channel();
        std::thread::spawn(move || {
            while let Ok(Some(message)) = hear(&mut input) {
                let over = matches!(message, FromHands::Over { .. });
                if send.send(message).is_err() || over {
                    break;
                }
            }
            let _ = input.get_ref().shutdown(Shutdown::Both);
        });
        Self {
            asks: process,
            answers,
        }
    }

    fn ask(&mut self, ask: ToHands) {
        say(&self.asks, &ask).expect("processo de entrada");
        match self.answers.recv_timeout(PATIENCE) {
            Ok(FromHands::Done) => {}
            Ok(FromHands::Over { pressed, .. }) => {
                panic!("agente encerrou antes da resposta, {pressed} itens pressionados")
            }
            Ok(_) => panic!("resposta fora de ordem do agente"),
            Err(error) => panic!("falta a resposta do agente, {error}"),
        }
    }

    fn tap(&mut self, key: u16) {
        self.ask(ToHands::Tap(key));
    }

    /// Sem esperar: o processo de entrada pode terminar antes de responder.
    fn tell(&mut self, ask: ToHands) {
        let _ = say(&self.asks, &ask);
    }

    /// Espera o processo terminar e devolve o que os aplicativos receberam. Nada pode ficar pressionado.
    fn over(self) -> Vec<Edge> {
        loop {
            match self.answers.recv_timeout(PATIENCE) {
                Ok(FromHands::Done) => {}
                Ok(FromHands::Over { edges, pressed }) => {
                    assert_eq!(pressed, 0, "ficou algo pressionado");
                    return edges;
                }
                Ok(FromHands::Late(_) | FromHands::Usage(_)) => panic!("medição não solicitada"),
                Err(why) => panic!("o processo de entrada não contou o que viu: {why}"),
            }
        }
    }
}

/// Como a sessão termina.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Plot {
    /// Pela tecla de saída, com a imagem da tela pedida e recusada antes.
    ExitKey,
    /// Pela tecla de saída, com a imagem da tela ligada o tempo todo.
    WithImage,
    /// Pela tecla de saída, com um botão do mouse pressionado.
    ExitWhileDragging,
    /// Pelo botão de quem recebe.
    ReceiverStops,
    /// O computador que controla sai da rede com uma tecla pressionada.
    NetworkLost,
    /// Quem recebe não permite.
    Refused,
}

impl Plot {
    fn of(n: usize) -> Self {
        match n % 10 {
            3..=5 => Self::WithImage,
            6 => Self::Refused,
            7 => Self::ExitWhileDragging,
            8 => Self::ReceiverStops,
            9 => Self::NetworkLost,
            _ => Self::ExitKey,
        }
    }

    fn describe(self) -> &'static str {
        match self {
            Self::ExitKey => "tecla de saída",
            Self::WithImage => "tecla de saída, com a imagem da tela",
            Self::ExitWhileDragging => "tecla de saída no meio de um arraste",
            Self::ReceiverStops => "botão de quem recebe",
            Self::NetworkLost => "queda da rede com uma tecla pressionada",
            Self::Refused => "pedido recusado",
        }
    }
}

/// Quem controla, quem recebe e quem só olha. A cada duas sessões os papéis se invertem, e a cada seis todos os
/// pares passaram pelos dois.
fn roles(n: usize) -> [usize; 3] {
    [
        [0, 1, 2],
        [1, 0, 2],
        [1, 2, 0],
        [2, 1, 0],
        [2, 0, 1],
        [0, 2, 1],
    ][n % 6]
}

/// Um computador compara o número com o outro, como duas pessoas fariam.
fn pair(a: &mut Side, b: &mut Side) {
    let address = find_by_address(a, b, true);
    a.click(format!("Parear: {address}"));
    a.see("Compare estes números");
    b.see("Compare estes números");
    let number = |side: &mut Side| -> Vec<String> {
        let is_group = |t: &String| t.len() == 5 && t.bytes().all(|b| b.is_ascii_digit());
        let texts = side.ask(ToWindow::Read);
        texts.into_iter().filter(is_group).collect()
    };
    let here = number(a);
    assert_eq!(here.len(), 12);
    assert!(here == number(b), "os números precisam ser iguais");
    a.click("É igual");
    b.click("É igual");
    a.see(format!("{} está pareado com este computador.", b.name));
    b.see(format!("{} está pareado com este computador.", a.name));
    a.acknowledge();
    b.acknowledge();
    b.click("Parar");
}

/// `b` fica visível, e só ele.
fn appear(b: &mut Side, newcomers: bool) {
    b.click("Receber");
    if newcomers && b.shows("Aceitar um computador novo") {
        b.click("Aceitar um computador novo");
    }
    b.click("Ficar visível por 2 minutos");
    b.see(format!("Visível como {}", b.name));
}

/// `a` digita o endereço que aparece em `b`. Devolve o endereço.
fn find_by_address(a: &mut Side, b: &mut Side, newcomers: bool) -> String {
    appear(b, newcomers);
    let texts = b.ask(ToWindow::Read);
    let address = texts
        .into_iter()
        .find(|t| t.parse::<std::net::SocketAddr>().is_ok());
    let address = address.expect("endereço na tela");
    a.click("Controlar");
    let field = "Ou digite o endereço que aparece no outro computador";
    a.ask(ToWindow::Write(field.into(), address.clone()));
    a.click("Procurar endereço");
    address
}

/// Uma sessão inteira. Devolve quantas descidas e subidas foram conferidas.
fn session(sides: &mut [Side; 3], n: usize, edges: usize) -> usize {
    let Ok([a, b, other]) = sides.get_disjoint_mut(roles(n)) else {
        unreachable!("três computadores diferentes");
    };
    exercise(a, b, Some(other), n, edges, n % 4 < 2)
}

fn exercise(
    a: &mut Side,
    b: &mut Side,
    other: Option<&mut Side>,
    n: usize,
    edges: usize,
    search: bool,
) -> usize {
    let plot = Plot::of(n);
    // Um endereço digitado antes, onde ninguém mais recebe, leva alguns segundos para sair da lista.
    a.click("Controlar");
    a.ask(ToWindow::Miss("Pronto para receber".into()));
    if search {
        appear(b, false);
        a.click("Procurar na rede");
    } else {
        find_by_address(a, b, false);
    }
    // Um par também pode ser chamado sem estar à vista, no último endereço conhecido, que aqui já mudou.
    a.see("Pronto para receber");
    let with_video = matches!(plot, Plot::ExitKey | Plot::WithImage);
    if with_video {
        a.click("Pedir também a imagem da tela");
    }
    a.click(format!("Controlar: {}", b.name));
    b.see(format!("{} quer usar este computador", a.name));
    assert_eq!(b.shows("Imagem da tela"), with_video);
    let between_hosts = other.is_none();
    if let Some(other) = other {
        assert!(!other.shows("quer usar este computador"));
    }
    if plot == Plot::Refused {
        b.click("Recusar");
        b.see(format!("Você recusou o pedido de {}.", a.name));
        a.see("O pedido foi recusado no outro computador.");
        b.click("Parar");
        finish(a, b, search, with_video);
        return 0;
    }

    if plot == Plot::WithImage {
        b.click("Imagem da tela");
    }
    b.click("Permitir");
    a.see(format!("Conectado com {}", b.name));
    if plot == Plot::WithImage {
        a.see("Teclado, mouse e imagem da tela permitidos.");
        b.ask(ToWindow::Choose);
        a.see("A imagem está chegando.");
        b.see(format!("A imagem desta tela aparece em {}.", a.name));
    } else {
        a.see("Teclado e mouse permitidos.");
    }
    let (mut hands, mut there) = (a.hands(), b.hands());
    a.click("Testar a tecla");
    a.see("Aperte e solte F8.");
    hands.tap(EXIT);
    a.see("F8 funciona neste teclado.");
    a.click("Começar a controlar");
    a.see(format!("Controlando {}", b.name));
    b.see(format!("{} está usando este computador", a.name));

    // Na prova de rede entre máquinas, confira o deslocamento antes do
    // tráfego misto. Cada sessão ganha uma mesa nova, com o cursor na origem.
    if between_hosts && plot == Plot::ExitWhileDragging {
        custo::drive(&hands, 1);
        there.ask(ToHands::Check(1_000));
        hands.ask(ToHands::Check(0));
    }
    let seed = n as u64;
    let mut expected = Edge::done(&script(seed, edges));
    hands.ask(ToHands::Play { seed, edges });
    let held = match plot {
        Plot::ExitWhileDragging => Some(1),
        Plot::NetworkLost => Some(3),
        Plot::ExitKey | Plot::WithImage | Plot::ReceiverStops | Plot::Refused => None,
    };
    if let Some(button) = held {
        expected.push(Edge::Button(button, true));
        hands.ask(ToHands::Button(button, true));
    }
    // Sair descarta de propósito o que ainda não saiu daqui. O ensaio é do que já estava em uso lá.
    there.ask(ToHands::Await(expected.len()));
    let (here, away) = match plot {
        Plot::ReceiverStops => {
            b.click("Encerrar");
            let here = format!("{} encerrou o controle.", b.name);
            (here, "Você encerrou o controle.".into())
        }
        Plot::NetworkLost => {
            a.ask(ToWindow::Network(false));
            ("A rede escolhida saiu do ar".into(), "Fechar".into())
        }
        Plot::ExitKey | Plot::WithImage | Plot::ExitWhileDragging | Plot::Refused => {
            hands.tell(ToHands::Tap(EXIT));
            let away = format!("{} encerrou o controle.", a.name);
            ("Você encerrou o controle.".to_owned(), away)
        }
    };
    a.see(here);
    b.see(away);
    if let Some(button) = held {
        // Quem recebe já soltou por conta própria, e só agora a pessoa solta de verdade.
        expected.push(Edge::Button(button, false));
        hands.tell(ToHands::Button(button, false));
    }
    let received = there.over();
    if received != expected {
        let place = received.iter().zip(&expected).position(|(a, b)| a != b);
        panic!(
            "{plot:?}: {} recebidas e {} feitas, primeira diferença em {place:?}",
            received.len(),
            expected.len()
        );
    }
    // Aqui os aplicativos só viram o ensaio da tecla de saída e o que foi solto depois de voltar.
    let local = hands.over();
    let own = |edge: &Edge| matches!(edge, Edge::Key(EXIT, _) | Edge::Button(1 | 3, false));
    assert!(local.iter().all(own), "{plot:?}: entrada local inesperada");
    if plot == Plot::NetworkLost {
        a.ask(ToWindow::Network(true));
        a.ask(ToWindow::Miss("não está em nenhuma rede".into()));
    }
    finish(a, b, search, with_video);
    received.len()
}

/// Deixa as duas janelas como estavam.
fn finish(a: &mut Side, b: &mut Side, search: bool, with_video: bool) {
    a.acknowledge();
    b.acknowledge();
    if search && a.shows("Parar de procurar") {
        a.click("Parar de procurar");
    }
    if with_video {
        a.click("Pedir também a imagem da tela");
    }
}

fn run(sessions: usize, edges: usize) {
    let mut sides = ["Mesa", "Sala", "Visita"].map(Side::open);
    for [a, b] in [[0, 1], [1, 2], [2, 0]] {
        let Ok([a, b]) = sides.get_disjoint_mut([a, b]) else {
            unreachable!("dois computadores diferentes");
        };
        pair(a, b);
    }
    let started = Instant::now();
    let mut done: BTreeMap<Plot, (usize, usize)> = BTreeMap::new();
    for n in 0..sessions {
        let count = session(&mut sides, n, edges);
        let row = done.entry(Plot::of(n)).or_default();
        row.0 += 1;
        row.1 += count;
    }
    let mut report = String::from(
        "| Como terminou | Sessões | Descidas e subidas conferidas |\n|---|---:|---:|\n",
    );
    for (plot, (sessions, edges)) in &done {
        let _ = writeln!(report, "| {} | {sessions} | {edges} |", plot.describe());
    }
    let edges: usize = done.values().map(|(_, edges)| edges).sum();
    let _ = writeln!(report, "| **Total** | **{sessions}** | **{edges}** |");
    println!("{report}\n{:.0} s", started.elapsed().as_secs_f32());
    if let Some(path) = std::env::var_os("KKVM_RELATORIO") {
        match std::fs::write(&path, &report) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => panic!("pasta de {path:?}"),
            Err(error) => panic!("{path:?}: {error}"),
        }
    }
}

/// Todos os pares nos dois papéis e todos os fins.
#[test]
fn dez_sessoes_alternando_os_papeis() {
    run(10, 200);
}

/// O critério completo, com cem mil descidas e subidas. Leva alguns minutos.
#[test]
#[ignore = "leva alguns minutos"]
fn cem_sessoes_alternando_os_papeis() {
    run(100, 1_200);
}
