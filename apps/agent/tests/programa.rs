//! O programa de verdade, com o sistema de verdade. Só pergunta: não captura, não aplica e não pede permissão.

use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use kkvm_ipc::{Event, Frames, Order, frame};
use kkvm_platform::Function;

/// Folga para uma máquina ocupada.
const PATIENCE: Duration = Duration::from_secs(30);

fn start() -> Child {
    Command::new(env!("CARGO_BIN_EXE_kluser-kvm-agent"))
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

#[test]
fn responde_o_que_este_computador_consegue() {
    let mut child = start();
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
    for _ in 0..2 {
        input.write_all(&frame(&Order::Diagnose)).expect("pedido");
        match events.recv_timeout(PATIENCE).expect("resposta") {
            Event::Capabilities(session, list) => {
                println!("{session:?}: {list:#?}");
                assert_eq!(list.len(), Function::ALL.len());
            }
            other => panic!("{other:?}"),
        }
    }
    leaves(child);
}

#[test]
fn sem_painel_nao_fica_nada_para_tras() {
    leaves(start());
}
