//! O programa de verdade, com o sistema de verdade. Só pergunta: não captura, não aplica e não pede permissão.

use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use kkvm_ipc::{Capability, Event, Frames, Order, frame};
use kkvm_platform::{Function, SessionKind};

/// Folga para uma máquina ocupada.
const PATIENCE: Duration = Duration::from_secs(30);

fn program() -> Command {
    Command::new(env!("CARGO_BIN_EXE_kluser-kvm-agent"))
}

fn start(mut program: Command) -> Child {
    program
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("programa")
}

/// Fechar o pipe é a despedida: o programa termina sozinho.
fn leaves(mut child: Child) {
    drop(child.stdin.take());
    let deadline = Instant::now() + PATIENCE;
    let status = loop {
        if let Some(status) = child.try_wait().expect("estado") {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("o programa não terminou");
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(status.success(), "{status}");
}

/// O que o programa responde na segunda vez: o mesmo processo atende mais de uma pergunta.
fn diagnosis(program: Command) -> (SessionKind, Vec<Capability>) {
    let mut child = start(program);
    let mut output = child.stdout.take().expect("saída");
    let (heard, events) = channel();
    std::thread::spawn(move || {
        let (mut frames, mut chunk) = (Frames::default(), [0; 4_096]);
        while let Ok(n @ 1..) = output.read(&mut chunk) {
            frames.push(&chunk[..n]);
            while let Some(event) = frames.pop().expect("mensagem") {
                let _ = heard.send(event);
            }
        }
    });
    let input = child.stdin.as_mut().expect("entrada");
    let [_, answer] = [(); 2].map(|()| {
        input.write_all(&frame(&Order::Diagnose)).expect("pedido");
        match events.recv_timeout(PATIENCE).expect("resposta") {
            Event::Capabilities(session, list) => (session, list),
            other => panic!("{other:?}"),
        }
    });
    leaves(child);
    answer
}

#[test]
fn responde_o_que_este_computador_consegue() {
    let (session, list) = diagnosis(program());
    println!("{session:?}: {list:#?}");
    assert_eq!(list.len(), Function::ALL.len());
}

/// A pessoa fica sabendo por que nada é oferecido. A rede não depende da sessão.
#[cfg(target_os = "linux")]
#[test]
fn sem_sessao_grafica_diz_o_que_falta() {
    use kkvm_platform::{Availability, Missing};
    let mut program = program();
    for name in ["DISPLAY", "WAYLAND_DISPLAY", "XDG_SESSION_TYPE"] {
        program.env_remove(name);
    }
    let (session, list) = diagnosis(program);
    assert_eq!(session, SessionKind::None);
    let missing = Availability::Unavailable(Missing::GraphicalSession);
    let answers: Vec<_> = list.iter().map(|c| (c.function, c.availability)).collect();
    assert_eq!(
        answers,
        [
            (Function::Control, missing),
            (Function::Receive, missing),
            (Function::ShareScreen, missing),
            (Function::Discover, Availability::Unverified),
        ]
    );
}

#[test]
fn sem_painel_nao_fica_nada_para_tras() {
    leaves(start(program()));
}
