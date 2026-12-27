//! PROVISÓRIO: fatos que só dá para medir em uma máquina descartável. Sai antes da revisão.

use crate::cenarios::{Guard, Stop, control, go, injector, until};
use crate::janela::{Lab, front};
use kkvm_platform::{Cancel, Function, Injector, KeyUsage, Phase, Platform};
use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_graphics::{
    CGDisplayIsAsleep, CGEvent, CGEventSource, CGEventSourceStateID, CGMainDisplayID,
    CGSessionCopyCurrentDictionary, CGWindowListCopyWindowInfo, CGWindowListOption,
};
use std::process::Command;
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

fn owners() -> Vec<String> {
    let Some(list) = CGWindowListCopyWindowInfo(CGWindowListOption::OptionOnScreenOnly, 0) else {
        return Vec::new();
    };
    // SAFETY: o sistema documenta uma lista de dicionários com chaves em texto.
    let list =
        unsafe { CFRetained::cast_unchecked::<CFArray<CFDictionary<CFString, CFType>>>(list) };
    let mut all: Vec<String> = list
        .iter()
        .map(|w| {
            let value = |key| w.get(&CFString::from_static_str(key));
            let name = value("kCGWindowOwnerName")
                .and_then(|v| v.downcast::<CFString>().ok())
                .map(|s| s.to_string())
                .unwrap_or_default();
            let layer = value("kCGWindowLayer")
                .and_then(|v| v.downcast::<CFNumber>().ok())
                .and_then(|n| n.as_i32())
                .unwrap_or(-1);
            format!("{name}:{layer}")
        })
        .collect();
    all.dedup();
    all
}

fn press(inject: &mut dyn Injector, held: &[u16], usage: u16) {
    let mut key = |usage, phase| {
        let result = inject.key(KeyUsage::keyboard(usage), phase, false);
        if result.is_err() {
            println!("  tecla {usage:#x}: {result:?}");
        }
    };
    held.iter().for_each(|k| key(*k, Phase::Down));
    key(usage, Phase::Down);
    key(usage, Phase::Up);
    sleep(Duration::from_millis(200));
    held.iter().rev().for_each(|k| key(*k, Phase::Up));
}

pub fn custo(_: Box<dyn Platform>) {
    let hid = CGEventSourceStateID::HIDSystemState;
    let start = Instant::now();
    let mut held = 0;
    for i in 0..20_000u32 {
        held += u32::from(CGEventSource::key_state(hid, (i % 128) as u16));
    }
    println!("consulta de tecla: {:?} ({held})", start.elapsed() / 20_000);
    let start = Instant::now();
    for _ in 0..2_000 {
        std::hint::black_box(CGEvent::new(None));
    }
    println!("posição do cursor: {:?}", start.elapsed() / 2_000);
    let start = Instant::now();
    for _ in 0..2_000 {
        std::hint::black_box(CGSessionCopyCurrentDictionary());
    }
    println!("sessão: {:?}", start.elapsed() / 2_000);
}

pub fn atalhos(platform: Box<dyn Platform>) {
    let lab = Lab::open();
    let mut inject = injector(&*platform);
    println!("janelas: {:?}", owners());
    let mark = lab.mark();
    press(&mut *inject, &[0xE3], 0x2B);
    sleep(Duration::from_secs(1));
    println!(
        "Cmd+Tab: {:?}; na frente a janela de ensaio: {}",
        lab.since(mark),
        front().is_some_and(|(pid, _)| pid == lab.pid())
    );
    press(&mut *inject, &[0xE3], 0x2C);
    sleep(Duration::from_secs(2));
    println!("Cmd+Espaço: {:?}", owners());
    press(&mut *inject, &[], 0x29);
    sleep(Duration::from_secs(1));
    press(&mut *inject, &[0xE0], 0x52);
    sleep(Duration::from_secs(2));
    println!("Ctrl+Cima: {:?}", owners());
    press(&mut *inject, &[], 0x29);
    sleep(Duration::from_secs(1));
    println!("Esc: {:?}", owners());
}

fn shell(program: &str, args: &[&str]) -> String {
    match Command::new(program).args(args).output() {
        Ok(out) => format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout).trim(),
            String::from_utf8_lossy(&out.stderr).trim()
        ),
        Err(error) => error.to_string(),
    }
}

pub fn midia(platform: Box<dyn Platform>) {
    let _lab = Lab::open();
    let mut inject = injector(&*platform);
    let volume = || shell("osascript", &["-e", "get volume settings"]);
    println!("antes: {}", volume());
    for usage in [0xE2, 0xEA, 0xEA] {
        for phase in [Phase::Down, Phase::Up] {
            let result = inject.key(KeyUsage::consumer(usage), phase, false);
            println!("  {usage:#x} {phase:?}: {result:?}");
        }
        sleep(Duration::from_millis(500));
        println!("depois de {usage:#x}: {} {:?}", volume(), owners());
    }
}

pub fn filho_sem_permissao(platform: Box<dyn Platform>) {
    let diagnosis = platform.diagnosis();
    let c = diagnosis.check(Function::Control);
    println!("sessão: {:?}", diagnosis.session());
    println!("consulta: {:?} {:?}", c.availability, c.help);
    println!("captura: {:?}", platform.capture().err());
    println!(
        "aplicação: {:?}",
        platform.injector(&Cancel::default()).err()
    );
    println!("observação: {:?}", platform.local_watch().err());
    println!("janelas antes do pedido: {:?}", owners());
    println!(
        "pedido: {:?}",
        diagnosis.request(Function::Control).availability
    );
    sleep(Duration::from_secs(4));
    println!("janelas depois do pedido: {:?}", owners());
    println!("fim");
}

pub fn sem_permissao(_: Box<dyn Platform>) {
    let out = std::env::temp_dir().join("sem-permissao.txt");
    let _ = std::fs::remove_file(&out);
    let path = out.to_str().unwrap();
    let program = std::env::current_exe().unwrap();
    println!(
        "submit: {}",
        shell(
            "launchctl",
            &[
                "submit",
                "-l",
                "kkvm.ensaio",
                "-o",
                path,
                "-e",
                path,
                "--",
                program.to_str().unwrap(),
                "filho-sem-permissao"
            ]
        )
    );
    let start = Instant::now();
    loop {
        let text = std::fs::read_to_string(&out).unwrap_or_default();
        if text.contains("fim") || start.elapsed() > Duration::from_secs(18) {
            println!("remove: {}", shell("launchctl", &["remove", "kkvm.ensaio"]));
            println!("{text}");
            return;
        }
        sleep(Duration::from_millis(250));
    }
}

pub fn tela_apagada(platform: Box<dyn Platform>) {
    let _lab = Lab::open();
    let mut inject = injector(&*platform);
    let asleep = || CGDisplayIsAsleep(CGMainDisplayID());
    println!("apagada antes: {}", asleep());
    println!("pmset: {}", shell("pmset", &["displaysleepnow"]));
    let start = Instant::now();
    while !asleep() && start.elapsed() < Duration::from_secs(8) {
        sleep(Duration::from_millis(50));
    }
    println!("apagada: {} em {:?}", asleep(), start.elapsed());
    sleep(Duration::from_secs(1));
    println!("mover: {:?}", inject.move_by(2_560, 0));
    let start = Instant::now();
    while asleep() && start.elapsed() < Duration::from_secs(5) {
        sleep(Duration::from_millis(50));
    }
    println!(
        "apagada depois de mover: {} em {:?}",
        asleep(),
        start.elapsed()
    );
    println!(
        "tecla: {:?}",
        inject.key(KeyUsage::keyboard(0xE1), Phase::Down, false)
    );
    let _ = inject.key(KeyUsage::keyboard(0xE1), Phase::Up, false);
    sleep(Duration::from_secs(2));
    println!("apagada depois da tecla: {}", asleep());
}

fn session() -> String {
    CGSessionCopyCurrentDictionary().map_or("nenhuma".into(), |s| {
        format!("{s:?}").replace('\n', " ").replace("  ", " ")
    })
}

pub fn bloqueio(platform: Box<dyn Platform>) {
    let lab = Lab::open();
    let mut inject = injector(&*platform);
    go(&mut *inject, lab.center());
    let mut watch = platform.local_watch().expect("observação");
    let sink = Arc::new(Stop::default());
    watch.start(Arc::clone(&sink) as _).expect("observação");
    let mut capture = platform.capture().expect("captura");
    let (guard, _reader) = Guard::new();
    control(&mut *capture, &guard);
    println!("sessão: {}", session());
    let start = Instant::now();
    // Ctrl+Cmd+Q, mantidas até a perda, como quem bloqueia o outro computador pelo atalho.
    let keys = [0xE0, 0xE3, 0x14].map(KeyUsage::keyboard);
    for key in keys {
        println!("  desce: {:?}", inject.key(key, Phase::Down, false));
    }
    let took = until("captura encerrada pelo bloqueio", || guard.lost().is_some());
    let held = || {
        [0x3B, 0x37, 0x0C]
            .map(|c| CGEventSource::key_state(CGEventSourceStateID::CombinedSessionState, c))
    };
    println!("mantidas no bloqueio: {:?}", held());
    for key in keys.into_iter().rev() {
        println!("  sobe: {:?}", inject.key(key, Phase::Up, false));
    }
    sleep(Duration::from_millis(300));
    println!("depois de soltar com a tela bloqueada: {:?}", held());
    println!(
        "captura: {:?} em {took:.0} ms (total {:?})",
        guard.lost(),
        start.elapsed()
    );
    println!("sessão: {}", session());
    sleep(Duration::from_secs(2));
    println!("sessão: {}", session());
    println!("observação avisou: {}", *sink.changed.lock().unwrap());
    println!(
        "tecla: {:?}",
        inject.key(KeyUsage::keyboard(0x04), Phase::Down, false)
    );
    println!("janelas: {:?}", owners());
}
