//! P06: a tecla de saída, a cauda de teclas mantidas e a supervisão.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

use kkvm_guard::*;
use kkvm_platform::{DeviceError, KeyUsage, Phase, ScrollUnit, Tap, TapState, Verdict};

struct Counting;

thread_local! {
    static ALLOCS: Cell<u64> = const { Cell::new(0) };
}

// SAFETY: repassa tudo ao alocador do sistema; a contagem não aloca.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
        // SAFETY: mesmas garantias recebidas de quem chama.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: mesmas garantias recebidas de quem chama.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

const F8: KeyUsage = KeyUsage::keyboard(0x41);
const A: KeyUsage = KeyUsage::keyboard(0x04);
const SHIFT: KeyUsage = KeyUsage::keyboard(0xE1);
const NEW: Option<bool> = Some(false);
const REPEAT: Option<bool> = Some(true);

fn active() -> (Arc<Gate>, GateReader) {
    let (gate, reader) = Gate::new(F8);
    assert!(gate.rehearse());
    gate.key(F8, Phase::Down, NEW);
    gate.key(F8, Phase::Up, NEW);
    assert!(gate.finish_rehearsal());
    assert!(gate.engage());
    (gate, reader)
}

fn drain(reader: &mut GateReader) -> Vec<Captured> {
    let mut out = Vec::new();
    reader.drain(&mut |c| out.push(c));
    out
}

#[test]
fn ociosa_deixa_tudo_passar() {
    let (gate, mut reader) = Gate::new(F8);
    assert_eq!(gate.key(A, Phase::Down, NEW), Verdict::Pass);
    assert_eq!(gate.key(F8, Phase::Down, NEW), Verdict::Pass);
    assert_eq!(gate.motion(10, 10), Verdict::Pass);
    assert_eq!(gate.scroll(0, 120, ScrollUnit::Notch120), Verdict::Pass);
    assert!(drain(&mut reader).is_empty());
}

#[test]
fn sem_ensaio_completo_nao_ativa() {
    let (gate, _reader) = Gate::new(F8);
    assert!(!gate.engage(), "sem ensaio");
    assert!(gate.rehearse());
    assert_eq!(
        gate.key(A, Phase::Down, NEW),
        Verdict::Pass,
        "o resto continua local"
    );
    assert!(!gate.finish_rehearsal(), "outra tecla não comprova");
    assert!(gate.rehearse());
    gate.key(F8, Phase::Down, REPEAT);
    gate.key(F8, Phase::Up, NEW);
    assert!(
        !gate.finish_rehearsal(),
        "repetição de uma tecla já mantida não comprova"
    );
    assert!(gate.rehearse());
    assert_eq!(gate.key(F8, Phase::Down, NEW), Verdict::Swallow);
    assert_eq!(gate.rehearsal(), Rehearsal::Pressed);
    assert!(!gate.finish_rehearsal(), "falta soltar");
    assert!(!gate.engage());
}

#[test]
fn ensaio_vale_para_uma_ativacao() {
    let (gate, _reader) = active();
    gate.disengage(ExitCause::Requested);
    gate.reset();
    assert!(!gate.engage(), "cada sessão exige novo ensaio");
}

#[test]
fn saida_durante_arraste_com_shift() {
    let (gate, mut reader) = active();
    gate.key(SHIFT, Phase::Down, NEW);
    gate.button(1, Phase::Down);
    gate.motion(256, 0);
    let sent = drain(&mut reader);
    assert_eq!(sent.len(), 3);
    assert_eq!(gate.key(F8, Phase::Down, NEW), Verdict::Swallow);
    assert_eq!(gate.exit_cause(), Some(ExitCause::ExitKey));
    assert!(
        drain(&mut reader).is_empty(),
        "a tecla de saída nunca é enviada"
    );
    // Uso local de volta no mesmo instante.
    assert_eq!(gate.motion(256, 0), Verdict::Pass);
    assert_eq!(gate.key(A, Phase::Down, NEW), Verdict::Pass);
    assert_eq!(gate.key(A, Phase::Up, NEW), Verdict::Pass);
    assert_eq!(gate.scroll(0, 120, ScrollUnit::Notch120), Verdict::Pass);
    // Só a cauda do que ficou pressionado é consumida.
    assert_eq!(gate.button(1, Phase::Up), Verdict::Swallow);
    assert_eq!(gate.key(SHIFT, Phase::Up, NEW), Verdict::Swallow);
    assert!(
        !gate.tail_finished(),
        "a tecla de saída ainda está pressionada"
    );
    assert_eq!(gate.key(F8, Phase::Up, NEW), Verdict::Swallow);
    assert!(gate.tail_finished());
    assert_eq!(gate.button(1, Phase::Down), Verdict::Pass);
}

#[test]
fn segurar_a_saida_nao_repete_no_aplicativo_nem_prende_o_resto() {
    for repeat in [REPEAT, None] {
        let (gate, _reader) = active();
        gate.key(F8, Phase::Down, NEW);
        for _ in 0..500 {
            assert_eq!(gate.key(F8, Phase::Down, repeat), Verdict::Swallow);
            assert_eq!(gate.key(A, Phase::Down, NEW), Verdict::Pass);
        }
    }
}

#[test]
fn soltura_perdida_nao_inutiliza_a_tecla() {
    let (gate, _reader) = active();
    gate.key(F8, Phase::Down, NEW);
    assert_eq!(
        gate.key(F8, Phase::Down, NEW),
        Verdict::Pass,
        "o sistema garante que é nova"
    );
    assert!(gate.tail_finished());
}

#[test]
fn tecla_pressionada_antes_de_comecar_solta_aqui() {
    let (gate, mut reader) = active();
    assert_eq!(gate.key(A, Phase::Up, NEW), Verdict::Pass);
    assert_eq!(gate.button(2, Phase::Up), Verdict::Pass);
    assert!(drain(&mut reader).is_empty());
}

#[test]
fn repeticao_automatica_nao_trafega() {
    for repeat in [REPEAT, None] {
        let (gate, mut reader) = active();
        gate.key(A, Phase::Down, NEW);
        for _ in 0..100 {
            assert_eq!(gate.key(A, Phase::Down, repeat), Verdict::Swallow);
        }
        gate.key(A, Phase::Up, NEW);
        assert_eq!(drain(&mut reader).len(), 2);
    }
}

#[test]
fn fila_cheia_encerra_e_descarta() {
    let (gate, mut reader) = active();
    for i in 0..2_000u32 {
        gate.button(
            (i % 8) as u8 + 1,
            if (i / 8) % 2 == 0 {
                Phase::Down
            } else {
                Phase::Up
            },
        );
    }
    assert_eq!(gate.exit_cause(), Some(ExitCause::Overload));
    assert_eq!(gate.motion(1, 1), Verdict::Pass);
    assert!(
        drain(&mut reader).is_empty(),
        "nada atrasado é enviado depois de encerrar"
    );
}

#[test]
fn saida_com_fila_cheia_continua_imediata() {
    let (gate, _reader) = active();
    for i in 0..QUEUE as u32 {
        gate.scroll(0, i as i32 % 3, ScrollUnit::Notch120);
    }
    assert_eq!(gate.mode(), Mode::Active);
    gate.key(F8, Phase::Down, NEW);
    assert_eq!(gate.exit_cause(), Some(ExitCause::ExitKey));
    assert_eq!(gate.motion(1, 0), Verdict::Pass);
}

#[test]
fn captura_perdida_ou_devolvida_encerra_uma_vez() {
    let (gate, _reader) = active();
    gate.state(TapState::Lost(DeviceError::Lost));
    assert_eq!(gate.exit_cause(), Some(ExitCause::Lost));
    gate.state(TapState::Disengaged);
    assert!(!gate.disengage(ExitCause::Supervision));
    assert_eq!(
        gate.exit_cause(),
        Some(ExitCause::Lost),
        "a primeira causa vence"
    );
    assert!(!gate.engage(), "nenhuma reativação automática");
}

#[test]
fn movimento_e_agregado_e_ancorado() {
    let (gate, mut reader) = active();
    for _ in 0..8_000 {
        gate.motion(3, -2);
    }
    gate.button(1, Phase::Down);
    for _ in 0..1_000 {
        gate.motion(1, 0);
    }
    let anchor = Totals {
        x: 24_000,
        y: -16_000,
    };
    assert_eq!(
        drain(&mut reader),
        [
            Captured::Button {
                button: 1,
                phase: Phase::Down,
                at: anchor
            },
            Captured::Motion(Totals {
                x: 25_000,
                y: -16_000
            }),
        ]
    );
}

#[test]
fn totais_dao_a_volta_sem_perder_a_diferenca() {
    let before = Totals {
        x: i32::MAX - 5,
        y: i32::MIN + 5,
    };
    let after = Totals {
        x: before.x.wrapping_add(20),
        y: before.y.wrapping_sub(20),
    };
    assert_eq!(after.since(before), (20, -20));
}

/// Captura e envio em threads diferentes: cada transição chega uma vez, na ordem, e nenhum
/// movimento passa à frente da transição que o precede.
#[test]
fn ordem_entre_threads() {
    const EDGES: i32 = 20_000;
    let (gate, mut reader) = active();
    // A captura não espera ninguém; aqui o produtor espera para que o teste meça ordem, e não a
    // sorte do escalonador em uma máquina ocupada.
    let consumed = Arc::new(AtomicI32::new(0));
    let producer = std::thread::spawn({
        let (gate, consumed) = (Arc::clone(&gate), Arc::clone(&consumed));
        move || {
            for i in 0..EDGES {
                while i - consumed.load(Ordering::Acquire) >= QUEUE as i32 / 2 {
                    if gate.mode() != Mode::Active {
                        return;
                    }
                    std::thread::yield_now();
                }
                // Depois da transição `i`, o total vale exatamente (i + 1) * 256.
                gate.motion(256, 0);
                gate.scroll(i, 0, ScrollUnit::Notch120);
            }
        }
    });
    let (mut next, mut position) = (0, 0);
    let deadline = Instant::now() + Duration::from_secs(40);
    while next < EDGES && Instant::now() < deadline && gate.mode() == Mode::Active {
        reader.wait(Duration::from_millis(50), &mut |c| match c {
            Captured::Scroll { dx, at, .. } => {
                assert_eq!(dx, next, "transição fora de ordem");
                assert_eq!(at.x, (next + 1) * 256, "âncora errada");
                assert!(position <= at.x, "movimento passou à frente da transição");
                position = at.x;
                next += 1;
            }
            Captured::Motion(t) => {
                assert!(
                    t.x >= position && t.x <= (next + 1) * 256,
                    "movimento adiantado"
                );
                position = t.x;
            }
            other => panic!("{other:?}"),
        });
        consumed.store(next, Ordering::Release);
    }
    gate.disengage(ExitCause::Requested);
    producer.join().unwrap();
    assert_eq!(next, EDGES, "causa: {:?}", gate.exit_cause());
}

/// B3, no trecho que é nosso: sem alocação por evento e muito abaixo do orçamento de 200 µs.
#[test]
fn retorno_de_captura_nao_aloca_nem_espera() {
    let (gate, mut reader) = active();
    let mut sink = |_| {};
    let mut spent = Vec::with_capacity(20_000);
    let before = ALLOCS.with(Cell::get);
    for i in 0..20_000u32 {
        let start = Instant::now();
        gate.motion(1, 1);
        if i % 8 == 0 {
            gate.key(A, if i % 16 == 0 { Phase::Down } else { Phase::Up }, None);
        }
        spent.push(start.elapsed());
        if i % 64 == 0 {
            reader.drain(&mut sink);
        }
    }
    assert_eq!(
        ALLOCS.with(Cell::get) - before,
        0,
        "o trecho de captura não pode alocar"
    );
    spent.sort_unstable();
    let p99 = spent[spent.len() * 99 / 100];
    println!(
        "captura simulada: p50 {:?}, p99 {:?}",
        spent[spent.len() / 2],
        p99
    );
    assert!(p99 < Duration::from_micros(200), "p99 {p99:?}");
}

#[test]
fn supervisor_cobra_progresso_e_nao_presenca() {
    let ms = Duration::from_millis;
    let mut s = Supervisor::default();
    s.watch(Source::Interface, ms(0));
    s.watch(Source::Network, ms(0));
    for t in (0..=2_000u32).step_by(100) {
        s.progress(Source::Network, t + 1, ms(u64::from(t)));
        s.progress(Source::Interface, t.min(300) + 1, ms(u64::from(t)));
        let expected = (t >= 800).then_some(Source::Interface);
        assert_eq!(s.stalled(ms(u64::from(t))), expected, "em {t} ms");
    }
    s.unwatch(Source::Interface);
    assert_eq!(s.stalled(ms(2_100)), None);
    s.progress(Source::Agent, 1, ms(2_100));
    assert_eq!(
        s.stalled(ms(9_000)),
        Some(Source::Network),
        "agente não cobrado não conta"
    );
}

#[test]
fn captura_que_caiu_antes_de_armar_nao_ativa() {
    for state in [
        TapState::Disengaged,
        TapState::Lost(DeviceError::SessionChanged),
    ] {
        let (gate, mut reader) = Gate::new(F8);
        gate.accept_proof();
        gate.expect_capture();
        gate.state(TapState::Engaged);
        assert_eq!(gate.capture_ended(), None);
        gate.state(state);
        assert_eq!(gate.capture_ended(), Some(state));
        assert!(!gate.engage(), "sem captura não há tecla de saída");
        assert_eq!(gate.mode(), Mode::Idle);
        assert_eq!(drain(&mut reader), [Captured::Engaged]);
        // Uma captura nova começa sem essa marca, com o ensaio ainda válido.
        gate.expect_capture();
        assert!(gate.engage());
    }
}

#[test]
fn captura_que_cai_durante_o_controle_diz_por_que() {
    let (gate, _reader) = active();
    gate.state(TapState::Lost(DeviceError::Permission));
    assert_eq!(gate.exit_cause(), Some(ExitCause::Lost));
    assert_eq!(
        gate.capture_ended(),
        Some(TapState::Lost(DeviceError::Permission))
    );
}

#[test]
fn quem_espera_pode_ser_acordado_por_outro_caminho() {
    let (gate, mut reader) = Gate::new(F8);
    let other = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        gate.wake();
        gate
    });
    let start = Instant::now();
    assert!(reader.wait(Duration::from_secs(5), &mut |_| panic!(
        "nada foi capturado"
    )));
    assert!(start.elapsed() < Duration::from_secs(1));
    other.join().unwrap();
}
