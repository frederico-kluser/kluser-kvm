//! PROVISÓRIO: fatos que só dá para medir em uma máquina descartável. Sai antes da revisão.

use crate::cenarios::{
    CAPS, COMMAND, DisableSecureEventInput, EnableSecureEventInput, F8, Guard, SPACE, Stop, TAB,
    control, cursor, describe, go, injector, leave, until, within,
};
use crate::fisico::Hardware;
use crate::janela::{Lab, front};
use kkvm_platform::{Cancel, Function, Injector, KeyUsage, Phase, Platform};
use objc2_core_foundation::{
    CFArray, CFDictionary, CFMachPort, CFNumber, CFRetained, CFRunLoop, CFString, CFType,
    kCFRunLoopCommonModes,
};
use objc2_core_graphics::{
    CGDisplayCopyAllDisplayModes, CGDisplayCopyDisplayMode, CGDisplayIsAsleep, CGDisplayMode,
    CGDisplaySetDisplayMode, CGEvent, CGEventField, CGEventSource, CGEventSourceStateID,
    CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy, CGEventType,
    CGMainDisplayID, CGSessionCopyCurrentDictionary, CGWindowListCopyWindowInfo,
    CGWindowListOption,
};
use objc2_io_kit::{IOHIDGetModifierLockState, IOHIDSetModifierLockState, kIOHIDCapsLockState};
use std::ffi::c_void;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::ptr::NonNull;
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

/// O que está na tela do runner, inclusive avisos do sistema.
pub fn janelas(_: Box<dyn Platform>) {
    println!("{:?}", owners());
    for name in ["UserNotificationCenter", "universalAccessAuthWarn"] {
        let script = format!(
            "tell application \"System Events\" to tell process \"{name}\" to get {{position, size}} \
             of window 1 & (value of static texts of window 1) & (name of buttons of window 1)"
        );
        println!("{name}: {}", shell("osascript", &["-e", &script]));
    }
    println!(
        "layout: {}",
        shell(
            "defaults",
            &["read", "com.apple.HIToolbox", "AppleSelectedInputSources"]
        )
    );
    println!("sessão: {}", session());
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

/// Quanto a leitura da trava demora a acompanhar uma troca.
pub fn trava(_: Box<dyn Platform>) {
    let connection = Hardware::open().0;
    let selector = kIOHIDCapsLockState as i32;
    let get = || {
        let mut on = false;
        // SAFETY: a conexão está aberta e o destino é nosso.
        let status = unsafe { IOHIDGetModifierLockState(connection, selector, &mut on) };
        assert_eq!(status, 0);
        on
    };
    let set = |on| assert_eq!(IOHIDSetModifierLockState(connection, selector, on), 0);
    let flag = |state| CGEventSource::flags_state(state).0 & 0x1_0000 != 0;
    let before = get();
    println!("antes: {before}");
    for turn in 0..12 {
        let want = !get();
        let start = Instant::now();
        set(want);
        let asked = start.elapsed();
        let mut seen: [Option<Duration>; 3] = [None; 3];
        while start.elapsed() < Duration::from_secs(1) && seen.contains(&None) {
            let now = [
                get(),
                flag(CGEventSourceStateID::HIDSystemState),
                flag(CGEventSourceStateID::CombinedSessionState),
            ];
            for (seen, now) in seen.iter_mut().zip(now) {
                if now == want {
                    seen.get_or_insert(start.elapsed());
                }
            }
        }
        println!("{want}: pedido em {asked:?}; IOKit, físico e sessão viram em {seen:?}");
        sleep(Duration::from_millis(if turn < 6 { 300 } else { 5 }));
    }
    for gap in [0, 1, 5, 20, 100] {
        sleep(Duration::from_millis(400));
        let base = get();
        let start = Instant::now();
        set(!base);
        sleep(Duration::from_millis(gap));
        set(base);
        let (mut last, mut changes) = (base, Vec::new());
        while start.elapsed() < Duration::from_millis(700) {
            let now = get();
            if now != last {
                changes.push((now, start.elapsed()));
                last = now;
            }
        }
        println!("ida e volta com {gap} ms: era {base}, ficou {last}; leituras: {changes:?}");
    }
    set(before);
    sleep(Duration::from_millis(300));
    println!("no fim: {}", get());
}

/// Mostra os eventos de modificador que passam pela sessão. Só ouve.
fn spy() {
    unsafe extern "C-unwind" fn look(
        _: CGEventTapProxy,
        kind: CGEventType,
        event: NonNull<CGEvent>,
        _: *mut c_void,
    ) -> *mut CGEvent {
        // SAFETY: o evento é válido durante a chamada.
        let given = Some(unsafe { event.as_ref() });
        let field = |f| CGEvent::integer_value_field(given, f);
        println!(
            "    tap: tipo {}, código {}, flags {:#x}, processo {}, estado {}, dados {:#x}",
            kind.0,
            field(CGEventField::KeyboardEventKeycode),
            CGEvent::flags(given).0,
            field(CGEventField::EventSourceUnixProcessID),
            field(CGEventField::EventSourceStateID),
            field(CGEventField::EventSourceUserData)
        );
        event.as_ptr()
    }
    std::thread::spawn(|| {
        // SAFETY: o tratador não usa o contexto, e a constante vem do sistema.
        let (port, modes) = unsafe {
            let port = CGEvent::tap_create(
                CGEventTapLocation::SessionEventTap,
                CGEventTapPlacement::HeadInsertEventTap,
                CGEventTapOptions::ListenOnly,
                1 << CGEventType::FlagsChanged.0,
                Some(look),
                std::ptr::null_mut(),
            );
            (port.expect("tap"), kCFRunLoopCommonModes)
        };
        let source = CFMachPort::new_run_loop_source(None, Some(&port), 0).expect("fonte");
        CFRunLoop::current()
            .expect("laço")
            .add_source(Some(&source), modes);
        CFRunLoop::run();
    });
    sleep(Duration::from_millis(300));
}

/// O que a troca da trava pelo IOKit faz aparecer para quem observa e para quem captura.
pub fn eco(platform: Box<dyn Platform>) {
    let hardware = Hardware::open();
    let _lab = Lab::open();
    spy();
    let mut inject = injector(&*platform);
    let mut watch = platform.local_watch().expect("observação");
    let sink = Arc::new(Stop::default());
    watch.start(Arc::clone(&sink) as _).expect("observação");
    for turn in ["liga", "desliga"] {
        for phase in [Phase::Down, Phase::Up] {
            println!("  Caps Lock aplicado, {turn}, {phase:?}");
            inject.key(CAPS, phase, false).expect("trava");
            sleep(Duration::from_millis(300));
        }
        let seen: Vec<_> = sink.keys.lock().unwrap().drain(..).collect();
        println!("observação viu como daqui: {seen:x?}");
    }
    for phase in [Phase::Down, Phase::Up] {
        println!("  Shift aplicado, {phase:?}");
        let shift = KeyUsage::keyboard(0xE1);
        inject.key(shift, phase, false).expect("tecla");
        sleep(Duration::from_millis(100));
    }
    let seen: Vec<_> = sink.keys.lock().unwrap().drain(..).collect();
    println!("observação viu como daqui: {seen:x?}");
    watch.stop();

    let selector = kIOHIDCapsLockState as i32;
    let state = || CGEventSource::flags_state(CGEventSourceStateID::HIDSystemState).0;
    let mut capture = platform.capture().expect("captura");
    let (guard, mut reader) = Guard::new();
    control(&mut *capture, &guard);
    println!("  a trava muda durante o controle, como o teclado faria");
    IOHIDSetModifierLockState(hardware.0, selector, true);
    sleep(Duration::from_millis(300));
    println!("trava: {:#x}", state());
    let mut seen = Vec::new();
    reader.drain(&mut |c| seen.push(describe(&c)));
    println!("captura viu: {seen:?}");
    leave(&mut *capture, &guard, hardware);
    sleep(Duration::from_millis(300));
    println!("trava depois de sair: {:#x}", state());
}

/// O segundo caminho da tecla de saída com Caps Lock ligado.
pub fn caps(platform: Box<dyn Platform>) {
    let hardware = Hardware::open();
    let _lab = Lab::open();
    let mut inject = injector(&*platform);
    let mut toggle = || {
        for phase in [Phase::Down, Phase::Up] {
            inject.key(CAPS, phase, false).expect("trava");
        }
    };
    let state = || CGEventSource::flags_state(CGEventSourceStateID::HIDSystemState).0;
    println!("flags físicas antes: {:#x}", state());
    toggle();
    println!("com a trava: {:#x}", state());
    let mut capture = platform.capture().expect("captura");
    let (guard, _reader) = Guard::new();
    control(&mut *capture, &guard);
    EnableSecureEventInput();
    hardware.tap(F8.1);
    let left = within(Duration::from_millis(90), || {
        guard.gate.exit_cause().is_some()
    });
    println!(
        "saída com Caps Lock e entrada segura: {left} {:?}",
        guard.gate.exit_cause()
    );
    DisableSecureEventInput();
    capture.stop();
    toggle();
    println!("depois: {:#x}", state());
}

/// Os dedos de quem faria o ensaio `pessoa`.
pub fn dedos(_: Box<dyn Platform>) {
    let hardware = Hardware::open();
    for _ in 0..18 {
        hardware.tap(0x00);
        hardware.motion(5, -5);
        hardware.button(0, true);
        hardware.button(0, false);
        hardware.wheel(1);
        sleep(Duration::from_millis(400));
        hardware.tap(0x64);
        sleep(Duration::from_millis(600));
    }
}

/// Uma segunda tela, virtual, à esquerda da principal e com o dobro de pixels por ponto.
pub fn telas(platform: Box<dyn Platform>) {
    let program = std::env::var("KKVM_TELAS").expect("auxiliar");
    let mut helper = Command::new(program)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("auxiliar");
    let mut lines = BufReader::new(helper.stdout.take().expect("saída")).lines();
    let mut until_line = |wanted: &str| {
        for line in lines.by_ref().map_while(Result::ok) {
            println!("  auxiliar: {line}");
            if line == wanted {
                return;
            }
        }
    };
    until_line("pronto");
    let lab = Lab::open();
    let mut inject = injector(&*platform);
    let screens = inject.monitors();
    println!("telas: {screens:?}");
    go(&mut *inject, (400.0, 300.0));
    // Atravessa a divisa em passos, como um mouse.
    for _ in 0..20 {
        inject.move_by(-40 * 256, 0).expect("passo");
    }
    sleep(Duration::from_millis(200));
    println!("atravessou de 400,300 com -800 pontos: {:?}", cursor());
    inject.move_by(-100_000 * 256, 0).expect("borda");
    sleep(Duration::from_millis(200));
    println!("borda esquerda: {:?}", cursor());
    for screen in &screens {
        let half = u32::MAX / 2;
        println!(
            "meio de {}: {:?}",
            screen.index,
            inject.move_to(screen.index, half, half)
        );
        sleep(Duration::from_millis(200));
        println!("  cursor: {:?}", cursor());
    }
    let hardware = Hardware::open();
    let mut capture = platform.capture().expect("captura");
    for screen in &screens {
        let half = u32::MAX / 2;
        let _ = inject.move_to(screen.index, half, half);
        sleep(Duration::from_millis(200));
        let before = cursor();
        let (guard, mut reader) = Guard::new();
        control(&mut *capture, &guard);
        for _ in 0..40 {
            hardware.motion(-60, 25);
            sleep(Duration::from_millis(2));
        }
        sleep(Duration::from_millis(100));
        let mut moved = Default::default();
        reader.drain(&mut |c| {
            if let kkvm_guard::Captured::Motion(totals) = c {
                moved = totals;
            }
        });
        println!(
            "controle na tela {}: {before:?} -> {:?}, {moved:?}",
            screen.index,
            cursor()
        );
        leave(&mut *capture, &guard, hardware);
        sleep(Duration::from_millis(100));
        println!("  depois de sair: {:?}", cursor());
        hardware.motion(-10, 5);
        sleep(Duration::from_millis(200));
        println!("  depois de andar -10,5: {:?}", cursor());
    }
    if let Some(second) = screens.iter().find(|s| !s.primary) {
        let half = u32::MAX / 2;
        let _ = inject.move_to(second.index, half, half);
        writeln!(helper.stdin.as_ref().expect("entrada"), "fim").expect("auxiliar");
        until_line("removida");
        println!("cursor sem a segunda tela: {:?}", cursor());
        println!("mover: {:?}", inject.move_by(-5 * 256, 0));
        println!("telas: {:?}", inject.monitors());
        println!("mover: {:?}", inject.move_by(-5 * 256, 0));
        sleep(Duration::from_millis(200));
        println!("cursor: {:?}", cursor());
        println!(
            "tela que saiu: {:?}",
            inject.move_to(second.index, half, half)
        );
    }
    drop(lab);
    let _ = helper.kill();
    let _ = helper.wait();
}

/// O mesmo atalho simulado no nível físico, solto e capturado.
pub fn atalhos_fisicos(platform: Box<dyn Platform>) {
    let hardware = Hardware::open();
    for captured in [true, false] {
        let lab = Lab::open();
        let mut capture = platform.capture().expect("captura");
        let (guard, _reader) = Guard::new();
        if captured {
            control(&mut *capture, &guard);
        }
        for (name, code) in [("Cmd+Tab", TAB.1), ("Cmd+Espaço", SPACE.1)] {
            let mark = lab.mark();
            hardware.modifier(COMMAND.1, 0x10_0008);
            hardware.tap(code);
            sleep(Duration::from_millis(200));
            hardware.modifier(COMMAND.1, 0);
            sleep(Duration::from_millis(1_300));
            println!(
                "físico {name}, capturado {captured}: {:?} {:?}",
                lab.since(mark),
                owners()
            );
        }
        if captured {
            leave(&mut *capture, &guard, hardware);
        }
        hardware.tap(0x35);
    }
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
    let mut watch = platform.local_watch().expect("observação");
    let sink = Arc::new(Stop::default());
    watch.start(Arc::clone(&sink) as _).expect("observação");
    let mut capture = platform.capture().expect("captura");
    let (guard, _reader) = Guard::new();
    control(&mut *capture, &guard);
    let shift = KeyUsage::keyboard(0xE1);
    println!("segura: {:?}", inject.key(shift, Phase::Down, false));
    let asleep = || CGDisplayIsAsleep(CGMainDisplayID());
    println!("apagada antes: {}; sessão: {}", asleep(), session());
    println!("pmset: {}", shell("pmset", &["displaysleepnow"]));
    let start = Instant::now();
    while !asleep() && start.elapsed() < Duration::from_secs(8) {
        sleep(Duration::from_millis(50));
    }
    println!("apagada: {} em {:?}", asleep(), start.elapsed());
    sleep(Duration::from_secs(1));
    println!("sessão: {}", session());
    println!(
        "captura: {:?}; observação avisou: {}",
        guard.lost(),
        *sink.changed.lock().unwrap()
    );
    println!("solta: {:?}", inject.key(shift, Phase::Up, false));
    let held = || CGEventSource::key_state(CGEventSourceStateID::CombinedSessionState, 0x38);
    let start = Instant::now();
    let free = within(Duration::from_secs(3), || !held());
    println!("solta de verdade: {free} em {:?}", start.elapsed());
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
    println!("acorda: {}", shell("caffeinate", &["-u", "-t", "2"]));
    println!("apagada: {}; sessão: {}", asleep(), session());
    println!(
        "aplica de novo: {:?}",
        platform.injector(&Cancel::default()).err()
    );
}

/// Troca a resolução só enquanto este processo existir.
pub fn geometria(platform: Box<dyn Platform>) {
    let _lab = Lab::open();
    let mut inject = injector(&*platform);
    let id = CGMainDisplayID();
    let size = |m: Option<&CGDisplayMode>| (CGDisplayMode::width(m), CGDisplayMode::height(m));
    println!("antes: {:?}", inject.monitors());
    // SAFETY: sem opções, e o sistema documenta uma lista de modos.
    let modes = unsafe {
        let modes = CGDisplayCopyAllDisplayModes(id, None).expect("modos");
        CFRetained::cast_unchecked::<CFArray<CGDisplayMode>>(modes)
    };
    let now = CGDisplayCopyDisplayMode(id);
    let sizes: Vec<_> = modes.iter().map(|m| size(Some(&m))).collect();
    println!("modos: {sizes:?}");
    let Some(other) = modes
        .iter()
        .find(|m| size(Some(m)) != size(now.as_deref()) && size(Some(m)).0 >= 800)
    else {
        println!("só há um modo");
        return;
    };
    inject.move_by(100_000 * 256, 100_000 * 256).expect("canto");
    sleep(Duration::from_millis(200));
    println!("canto antes: {:?}", cursor());
    // SAFETY: o modo veio da lista desta tela.
    let status = unsafe { CGDisplaySetDisplayMode(id, Some(&other), None) };
    sleep(Duration::from_secs(2));
    println!("troca: {status:?} para {:?}", size(Some(&other)));
    println!("cursor depois da troca: {:?}", cursor());
    // Sem consultar as telas antes: é o próprio movimento que precisa perceber.
    for _ in 0..2 {
        println!("mover: {:?}", inject.move_by(100_000 * 256, 100_000 * 256));
        sleep(Duration::from_millis(300));
        println!("canto depois: {:?}", cursor());
    }
    println!("depois: {:?}", inject.monitors());
}

fn session() -> String {
    CGSessionCopyCurrentDictionary().map_or("nenhuma".into(), |s| {
        format!("{s:?}").replace('\n', " ").replace("  ", " ")
    })
}

pub fn bloqueio(platform: Box<dyn Platform>) {
    let lab = Lab::open();
    let mut inject = injector(&*platform);
    go(&mut *inject, lab.spot());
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
