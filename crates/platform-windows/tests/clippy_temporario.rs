#![cfg(windows)]
//! Temporário: roda o clippy no código de Windows, que o CI ainda não confere, e mede `SetCursorPos`.

use std::io::Write;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{GetLastError, POINT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT, SendInput,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetCursorPos};

/// `println!` some quando o ensaio passa.
fn say(line: std::fmt::Arguments<'_>) {
    let _ = writeln!(std::io::stdout().lock(), "{line}");
}

fn is_disposable() -> bool {
    std::env::var_os("RUNNER_ENVIRONMENT").is_some_and(|kind| kind == "github-hosted")
}

fn cursor() -> (i32, i32) {
    let mut at = POINT::default();
    // SAFETY: `at` é válida para escrita.
    unsafe { GetCursorPos(&mut at) };
    (at.x, at.y)
}

fn nudge() {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 1,
                dy: 0,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_MOVE,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    // SAFETY: um único evento, com o tamanho da estrutura.
    unsafe { SendInput(1, &input, size_of::<INPUT>() as i32) };
}

#[test]
fn ponteiro() {
    if !is_disposable() {
        return;
    }
    for after_move in [false, true] {
        let (mut refused, mut late, mut never) = (0, 0, 0);
        let mut worst = Duration::ZERO;
        for step in 0..4_000 {
            let target = (300 + step % 200, 300 + step % 90);
            let before = cursor();
            if after_move {
                nudge();
            }
            let moved = cursor();
            // SAFETY: só move o ponteiro.
            let ok = unsafe { SetCursorPos(target.0, target.1) };
            // SAFETY: só lê o erro desta thread.
            let error = unsafe { GetLastError() };
            let started = Instant::now();
            let first = cursor();
            if ok == 0 {
                refused += 1;
            }
            if first == target {
                continue;
            }
            late += 1;
            while cursor() != target && started.elapsed() < Duration::from_millis(50) {
                std::hint::spin_loop();
            }
            if cursor() == target {
                worst = worst.max(started.elapsed());
            } else {
                never += 1;
            }
            if late <= 5 {
                say(format_args!(
                    "PONTEIRO passo {step}: antes {before:?}, movido {moved:?}, pedido {target:?}, \
                     lido {first:?}, ok {ok}, erro {error}, depois {:?}",
                    cursor()
                ));
            }
        }
        say(format_args!(
            "PONTEIRO depois de mover: {after_move}; recusas {refused}, tardios {late}, nunca {never}, \
             pior espera {worst:?}"
        ));
    }
}

#[test]
fn clippy() {
    if !is_disposable() {
        return;
    }
    let done = std::process::Command::new(env!("CARGO"))
        .args([
            "clippy",
            "-p",
            "kkvm-platform-windows",
            "--all-targets",
            "--locked",
        ])
        .args(["--", "-D", "warnings"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&done.stderr);
    say(format_args!("CLIPPY {}\n{text}", done.status));
    assert!(done.status.success());
}
