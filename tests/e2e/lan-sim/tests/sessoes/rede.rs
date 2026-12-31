//! Ensaio optativo em duas máquinas. O SSH conduz a bancada, sem encaminhar
//! as portas de descoberta, pareamento, entrada ou imagem do produto.

use std::env;
use std::process::Command;
use std::time::{Duration, Instant};

use super::{BENCH, Plot, Side, ToWindow, appear, exercise, pair};

fn setting(key: &str) -> String {
    let value = env::var(key).unwrap_or_else(|_| panic!("defina {key}"));
    // O ssh entrega os argumentos a um shell na outra ponta.
    assert!(
        !value.is_empty()
            && !value.starts_with('-')
            && value
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"@_./-".contains(&c)),
        "valor inválido para {key}"
    );
    value
}

fn connect() -> [Side; 2] {
    open("--rede")
}

fn open(mode: &str) -> [Side; 2] {
    let local = setting("KKVM_REDE");
    let host = setting("KKVM_SSH");
    let remote = setting("KKVM_REDE_REMOTA");
    let bin = setting("KKVM_BIN_REMOTO");
    assert!(bin.starts_with('/'), "use caminho absoluto no destino");

    let (address, processes) = Side::bench();
    let mut command = Command::new(env!("CARGO_BIN_EXE_lan-sim-janela"));
    command
        .args(["Mesa", mode, &local])
        .env(BENCH, address.to_string());
    let a = Side::launch("Mesa", command, processes);

    // Só as instruções e as conferências do agente sintético passam por
    // este retorno, em loopback. A janela recebe instruções pela entrada padrão.
    let (address, processes) = Side::bench();
    let mut ssh = Command::new("ssh");
    ssh.args([
        "-T",
        "-oControlPath=none",
        "-oBatchMode=yes",
        "-oStrictHostKeyChecking=yes",
        "-oExitOnForwardFailure=yes",
        "-oConnectTimeout=8",
        "-oServerAliveInterval=5",
        "-oServerAliveCountMax=2",
        "-R",
        &format!("{address}:{address}"),
        &host,
        "exec",
        "env",
        &format!("{BENCH}={address}"),
        &format!("{bin}/lan-sim-janela"),
        "Sala",
        mode,
        &remote,
    ]);
    let b = Side::launch("Sala", ssh, processes);
    [a, b]
}

#[test]
#[ignore = "exige duas máquinas autorizadas na mesma rede e SSH"]
fn controle_nos_dois_sentidos() {
    let [mut a, mut b] = connect();
    pair(&mut a, &mut b);
    // A conexão por endereço também precisa funcionar sem multicast.
    for n in [7, 3, 6, 8, 9] {
        let forward = exercise(&mut a, &mut b, None, n, 200, false);
        let reverse = exercise(&mut b, &mut a, None, n, 200, false);
        let cause = Plot::of(n).describe();
        println!("{cause}, transições conferidas na ida {forward}, na volta {reverse}");
    }
}

/// A janela inicial, sem anúncio, sem busca e sem entrada remota.
#[test]
#[ignore = "exige duas máquinas autorizadas na mesma rede e SSH"]
fn codigo_local() {
    let [mut a, mut b] = open("--codigo");
    b.see("Copiar");
    let code = b
        .ask(ToWindow::Read)
        .into_iter()
        .find(|s| {
            matches!(s.len(), 11 | 19)
                && s.split(' ')
                    .all(|part| part.len() == 3 && part.bytes().all(|b| b.is_ascii_digit()))
        })
        .expect("código de acesso na tela inicial");
    a.ask(ToWindow::Write(
        "Código do outro computador".into(),
        code.clone(),
    ));
    a.click("Conectar");
    for side in [&mut a, &mut b] {
        side.see("Compare estes números");
    }
    let groups = |side: &mut Side| {
        side.ask(ToWindow::Read)
            .into_iter()
            .filter(|text| text.len() == 5 && text.bytes().all(|b| b.is_ascii_digit()))
            .collect::<Vec<_>>()
    };
    let number = groups(&mut a);
    assert_eq!(number.len(), 12);
    assert!(number == groups(&mut b));
    a.click("É igual");
    b.click("É igual");
    b.see("Mesa quer ver sua tela");
    b.click("Sempre permitir a visualização");
    b.click("Permitir e salvar");
    for round in 1..=3 {
        a.see("Vendo a tela de Sala");
        b.see("A imagem desta tela aparece em Mesa.");
        assert!(!a.shows("Preparar controle"));
        let (here, there) = (a.hands(), b.hands());
        a.click("Encerrar");
        assert!(here.over().is_empty());
        assert!(there.over().is_empty());
        a.acknowledge();
        b.acknowledge();
        b.see("Pode ver esta tela");
        b.see("Copiar");
        println!("Visualizações por código ou atalho, sem entrada remota: {round}");
        match round {
            1 => a.click("Ver tela: Sala"),
            2 => {
                a.ask(ToWindow::Write(
                    "Código do outro computador".into(),
                    code.clone(),
                ));
                a.click("Conectar");
            }
            _ => {}
        }
    }
    b.click("Revogar acesso direto: Mesa");
    b.ask(ToWindow::Miss("Pode ver esta tela".into()));
    a.click("Ver tela: Sala");
    b.see("Mesa quer ver sua tela");
    b.click("Recusar");
    a.see("O pedido foi recusado no outro computador.");
}

/// O segundo convite chega depois de vencer o prazo do anúncio original.
#[test]
#[ignore = "duas máquinas autorizadas, SSH, multicast e dois minutos de espera"]
fn acesso_direto() {
    let [mut a, mut b] = connect();
    pair(&mut a, &mut b);
    a.ask(ToWindow::Miss("Pronto para receber".into()));
    b.click("Configurar acesso direto: Mesa");
    b.click("Incluir a imagem do monitor principal");
    b.click("Autorizar acesso direto");
    b.see("Disponível sem prazo");
    for round in 0..2 {
        if round == 1 {
            std::thread::sleep(Duration::from_secs(125));
        }
        a.click("Procurar na rede");
        a.see("Pronto para receber");
        a.click("Ver tela: Sala");
        a.see("Vendo a tela de Sala");
        b.see("A imagem desta tela aparece em Mesa.");
        let (here, there) = (a.hands(), b.hands());
        a.click("Encerrar");
        assert!(here.over().is_empty());
        assert!(there.over().is_empty());
        a.acknowledge();
        b.acknowledge();
        b.see("Disponível sem prazo");
        println!("Visualizações concluídas sem entrada remota: {}", round + 1);
    }
    b.click("Revogar acesso direto: Mesa");
    b.see("Configurar acesso direto");
    a.click("Procurar na rede");
    a.see("Pronto para receber");
    a.click("Ver tela: Sala");
    b.see("Mesa quer ver sua tela");
    b.click("Recusar");
    a.see("O pedido foi recusado no outro computador.");
}

/// B8. A sessão só começa depois da descoberta e de um novo aceite.
#[test]
#[ignore = "duas máquinas autorizadas, SSH, multicast e vários minutos"]
fn cem_mil_transicoes() {
    let [mut a, mut b] = connect();
    pair(&mut a, &mut b);
    let mut total = 0;
    for round in 0..10 {
        // Um convite com imagem e outro sem, alternando quem pede a imagem.
        let [first, second] = if round % 2 == 0 { [3, 8] } else { [8, 3] };
        total += exercise(&mut a, &mut b, None, round * 10 + first, 5_000, true);
        total += exercise(&mut b, &mut a, None, round * 10 + second, 5_000, true);
        println!("Sessões {}, transições conferidas {total}", (round + 1) * 2);
    }
    assert!(total >= 100_000);
}

#[test]
#[ignore = "exige duas máquinas autorizadas na mesma rede e SSH"]
fn trinta_descobertas() {
    let [mut a, mut b] = connect();
    pair(&mut a, &mut b);
    let mut samples = Vec::new();
    for _ in 0..15 {
        samples.push(discover(&mut a, &mut b));
        samples.push(discover(&mut b, &mut a));
    }
    samples.sort_unstable();
    let ok = samples.iter().filter(|&&ms| ms <= 3_000).count();
    println!("Descobertas em até 3 s: {ok}/30");
    for p in [50usize, 95, 99] {
        match samples[(p * samples.len()).div_ceil(100) - 1] {
            u128::MAX => println!("p{p} acima do prazo"),
            ms => println!("p{p} {ms} ms"),
        }
    }
    assert!(ok >= 29, "menos de 95% das descobertas em até 3 s");
}

fn discover(a: &mut Side, b: &mut Side) -> u128 {
    // Pareamento prévio por endereço. A tela só habilita o controle depois
    // de identificar o par pela chave, e o endereço antigo já deve ter sumido.
    a.click("Controlar");
    a.ask(ToWindow::Miss("Pronto para receber".into()));
    let start = Instant::now();
    appear(b, false);
    a.click("Procurar na rede");
    let elapsed = loop {
        if a.shows("Pronto para receber") {
            break start.elapsed().as_micros().div_ceil(1_000);
        }
        if start.elapsed() > Duration::from_secs(6) {
            break u128::MAX;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    a.click("Parar de procurar");
    b.click("Parar");
    b.ask(ToWindow::Miss("Visível como".into()));
    elapsed
}
