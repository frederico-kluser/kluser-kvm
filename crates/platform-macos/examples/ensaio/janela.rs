//! A janela de `apps/lab-window`, que conta o que recebeu.

use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGPoint, CGRect,
    CGSize,
};
use objc2_core_graphics::{CGWindowListCopyWindowInfo, CGWindowListOption};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::ptr::{NonNull, null};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

type Lines = Arc<(Mutex<Vec<(Instant, String)>>, Condvar)>;

pub struct Lab {
    child: Child,
    lines: Lines,
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementCreateApplication(pid: i32) -> *const CFType;
    fn AXUIElementCreateSystemWide() -> *const CFType;
    fn AXUIElementSetAttributeValue(element: &CFType, name: &CFString, value: &CFType) -> i32;
    fn AXUIElementCopyElementAtPosition(
        element: &CFType,
        x: f32,
        y: f32,
        out: *mut *const CFType,
    ) -> i32;
    fn AXUIElementGetPid(element: &CFType, out: *mut i32) -> i32;
}

/// Assume a posse de um objeto recém-criado ou copiado pelo sistema.
pub fn own(value: *const CFType) -> Option<CFRetained<CFType>> {
    // SAFETY: só recebe o que funções de cópia e criação devolvem, e elas entregam a posse.
    NonNull::new(value.cast_mut()).map(|v| unsafe { CFRetained::from_raw(v) })
}

/// Um aplicativo, visto pela acessibilidade.
pub fn application(pid: i32) -> Option<CFRetained<CFType>> {
    // SAFETY: criação simples, sem nada emprestado.
    own(unsafe { AXUIElementCreateApplication(pid) })
}

/// Traz um aplicativo para a frente.
pub fn bring_forward(pid: i32) {
    if let Some(app) = application(pid) {
        let name = CFString::from_static_str("AXFrontmost");
        // SAFETY: os tipos são os documentados.
        unsafe { AXUIElementSetAttributeValue(&app, &name, CFBoolean::new(true)) };
    }
}

/// De quem é o que está em um ponto da tela.
fn owner_at(x: f64, y: f64) -> Option<i32> {
    let mut out = null();
    let mut pid = 0;
    // SAFETY: os tipos são os documentados e os destinos são nossos.
    let status = unsafe {
        let screen = own(AXUIElementCreateSystemWide())?;
        AXUIElementCopyElementAtPosition(&screen, x as f32, y as f32, &mut out);
        AXUIElementGetPid(&*own(out)?, &mut pid)
    };
    (status == 0).then_some(pid)
}

/// Dono e área da janela comum que está na frente.
pub fn front() -> Option<(i32, CGRect)> {
    let options =
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let list = CGWindowListCopyWindowInfo(options, 0)?;
    // SAFETY: o sistema documenta uma lista de dicionários com chaves em texto.
    let list =
        unsafe { CFRetained::cast_unchecked::<CFArray<CFDictionary<CFString, CFType>>>(list) };
    list.iter().find_map(|window| {
        let value = |key| window.get(&CFString::from_static_str(key));
        let number = |key| value(key)?.downcast_ref::<CFNumber>()?.as_i32();
        if number("kCGWindowLayer") != Some(0) {
            return None;
        }
        let bounds = value("kCGWindowBounds")?.downcast::<CFDictionary>().ok()?;
        // SAFETY: o sistema documenta chaves em texto e valores numéricos.
        let bounds =
            unsafe { CFRetained::cast_unchecked::<CFDictionary<CFString, CFNumber>>(bounds) };
        let side = |key| bounds.get(&CFString::from_static_str(key))?.as_f64();
        let area = CGRect::new(
            CGPoint::new(side("X")?, side("Y")?),
            CGSize::new(side("Width")?, side("Height")?),
        );
        Some((number("kCGWindowOwnerPID")?, area))
    })
}

impl Lab {
    /// Abre a janela e espera que ela esteja na frente.
    pub fn open() -> Self {
        let here = std::env::current_exe().expect("caminho do programa");
        let program = here
            .ancestors()
            .nth(2)
            .expect("pasta de compilação")
            .join("kkvm-lab-window");
        let mut child = Command::new(&program)
            .args(["--segundos", "24"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap_or_else(|_| panic!("rode antes: cargo build -p kkvm-lab-window"));
        let output = child.stdout.take().expect("saída da janela");
        let lines = Lines::default();
        let written = Arc::clone(&lines);
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                let mut all = written.0.lock().unwrap();
                all.push((Instant::now(), line));
                written.1.notify_all();
            }
        });
        let lab = Self { child, lines };
        lab.expect(0, "pronta");
        for turn in 0..60 {
            if lab.is_front() && lab.since(0).iter().any(|l| l == "foco 1") {
                // O aplicativo termina de se arrumar antes da primeira tecla.
                std::thread::sleep(Duration::from_millis(300));
                return lab;
            }
            if turn % 20 == 10 {
                bring_forward(lab.pid());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("a janela de ensaio não veio para a frente");
    }

    pub fn pid(&self) -> i32 {
        self.child.id().cast_signed()
    }

    pub fn is_front(&self) -> bool {
        front().is_some_and(|(pid, _)| pid == self.pid())
    }

    /// Desiste se outra janela estiver na frente: a entrada iria para ela.
    pub fn check_front(&self) {
        assert!(
            self.is_front(),
            "a janela de ensaio perdeu o primeiro plano"
        );
    }

    /// Um ponto da janela, longe das bordas, que nada cobre: um aviso do sistema pode estar por cima
    /// dela, e o clique iria para ele.
    pub fn spot(&self) -> (f64, f64) {
        let area = front().expect("janela").1;
        let places = [0.5, 0.25, 0.75];
        let points = places.iter().flat_map(|v| places.map(|h| (h, *v)));
        points
            .map(|(h, v)| {
                (
                    (area.origin.x + area.size.width * h).round(),
                    (area.origin.y + area.size.height * v).round(),
                )
            })
            .find(|(x, y)| owner_at(*x, *y) == Some(self.pid()))
            .expect("a janela de ensaio está coberta")
    }

    /// Espera a janela contar tudo o que já recebeu.
    pub fn settle(&self) {
        let mut seen = self.mark();
        loop {
            std::thread::sleep(Duration::from_millis(300));
            let now = self.mark();
            if now == seen {
                return;
            }
            seen = now;
        }
    }

    pub fn mark(&self) -> usize {
        self.lines.0.lock().unwrap().len()
    }

    /// Tudo o que a janela recebeu desde `mark`.
    pub fn since(&self, mark: usize) -> Vec<String> {
        let all = self.lines.0.lock().unwrap();
        all[mark..].iter().map(|(_, l)| l.clone()).collect()
    }

    /// Espera uma linha com este começo e devolve quando ela chegou.
    pub fn wait(&self, mark: usize, start: &str) -> Option<(Instant, String)> {
        let limit = Instant::now() + Duration::from_secs(5);
        let mut all = self.lines.0.lock().unwrap();
        loop {
            if let Some(found) = all[mark..].iter().find(|(_, l)| l.starts_with(start)) {
                return Some(found.clone());
            }
            let left = limit.checked_duration_since(Instant::now())?;
            all = self.lines.1.wait_timeout(all, left).unwrap().0;
        }
    }

    pub fn expect(&self, mark: usize, start: &str) -> Instant {
        match self.wait(mark, start) {
            Some((at, _)) => at,
            None => panic!("a janela não recebeu “{start}”: {:?}", self.since(mark)),
        }
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
