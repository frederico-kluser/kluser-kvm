//! A fila entre a captura e a conexão.

use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::task::{Context, Poll, Wake, Waker};
use std::thread;
use std::time::{Duration, Instant};

use kkvm_media::{Area, Coded, End, Outlet, Quality, Shared, Sharing, fit};

const MS: Duration = Duration::from_millis(1);

fn frame(number: u8, key: bool) -> Coded {
    Coded {
        key,
        at: Instant::now(),
        bytes: Arc::new([number]),
    }
}

/// O próximo acontecimento, se já houver um.
fn now(sharing: &Sharing, room: bool) -> Option<Shared> {
    let mut next = pin!(sharing.next(room));
    match next.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(shared) => Some(shared),
        Poll::Pending => None,
    }
}

fn numbers(sharing: &Sharing) -> Vec<u8> {
    std::iter::from_fn(|| match now(sharing, true) {
        Some(Shared::Frame(frame)) => Some(frame.bytes[0]),
        None => None,
        other => panic!("{other:?}"),
    })
    .collect()
}

/// Se quem pede a vez ainda espera depois deste tempo.
fn waits(outlet: &Outlet, time: Duration) -> bool {
    let outlet = outlet.clone();
    // Ela termina quando o compartilhamento é descartado.
    let asked = thread::spawn(move || outlet.turn().is_some());
    thread::sleep(time);
    !asked.is_finished()
}

#[test]
fn nada_e_comprimido_antes_de_quem_assiste_estar_pronto() {
    let (sharing, outlet) = Sharing::new();
    assert_eq!(now(&sharing, true), None);
    let area = Area {
        x: -1_920,
        y: 0,
        width: 1_920,
        height: 1_080,
    };
    outlet.chosen(Some(area));
    assert_eq!(now(&sharing, false), Some(Shared::Chosen(Some(area))));
    assert!(waits(&outlet, 30 * MS));
    sharing.begin();
    // A vez foi para a thread que esperava, ou está livre.
    let turn = outlet.turn().expect("vez");
    drop(turn);
}

#[test]
fn o_primeiro_quadro_se_decodifica_sozinho_e_os_pedidos_valem_uma_vez() {
    let (sharing, outlet) = Sharing::new();
    sharing.begin();
    let first = outlet.turn().expect("vez");
    assert!(first.key);
    first.give(frame(1, true));
    let second = outlet.turn().expect("vez");
    assert!(!second.key);
    second.give(frame(2, false));
    assert_eq!(numbers(&sharing), [1, 2]);

    sharing.refresh();
    // Quem pulou o quadro, ou não atendeu ao pedido, recebe o pedido de novo.
    let skipped = outlet.turn().expect("vez");
    assert!(skipped.key);
    drop(skipped);
    let ignored = outlet.turn().expect("vez");
    assert!(ignored.key);
    ignored.give(frame(3, false));
    let done = outlet.turn().expect("vez");
    assert!(done.key);
    done.give(frame(4, true));
    assert_eq!(numbers(&sharing), [3, 4]);
    assert!(!outlet.turn().expect("vez").key);
}

fn place(x: i32) -> Option<Area> {
    Some(Area {
        x,
        y: 0,
        width: 1_920,
        height: 1_080,
    })
}

#[test]
fn um_monitor_que_muda_descarta_os_quadros_do_lugar_antigo() {
    let (sharing, outlet) = Sharing::new();
    outlet.chosen(place(0));
    assert_eq!(now(&sharing, true), Some(Shared::Chosen(place(0))));
    sharing.begin();
    outlet.turn().expect("vez").give(frame(1, true));
    let late = outlet.turn().expect("vez");
    // O mesmo lugar outra vez não é novidade.
    outlet.chosen(place(0));
    assert_eq!(now(&sharing, false), None);

    // Um quadro ainda esperava a rede, e outro era comprimido.
    outlet.chosen(place(1_920));
    late.give(frame(2, false));
    assert_eq!(now(&sharing, true), Some(Shared::Chosen(place(1_920))));
    assert_eq!(now(&sharing, true), None);
    sharing.begin();
    // As duas vezes voltaram, e a primeira começa de novo.
    let turns = [outlet.turn(), outlet.turn()].map(|t| t.expect("vez"));
    assert_eq!(turns.each_ref().map(|t| t.key), [true, false]);
    let [first, second] = turns;
    first.give(frame(3, true));
    second.give(frame(4, false));
    assert_eq!(numbers(&sharing), [3, 4]);
}

#[test]
fn os_quadros_esperam_quem_assiste_saber_do_lugar_novo() {
    let (sharing, outlet) = Sharing::new();
    outlet.chosen(place(0));
    now(&sharing, true);
    sharing.begin();
    outlet.chosen(None);
    assert!(waits(&outlet, 30 * MS));
    // A resposta ao lugar anterior chega quando o monitor já mudou outra vez.
    sharing.begin();
    assert!(waits(&outlet, 30 * MS));
    assert_eq!(now(&sharing, true), Some(Shared::Chosen(None)));
    assert!(waits(&outlet, 30 * MS));
    sharing.begin();
    outlet.turn().expect("vez").give(frame(1, true));
    assert_eq!(numbers(&sharing), [1]);
}

#[test]
fn com_a_rede_parada_so_dois_quadros_esperam() {
    let (sharing, outlet) = Sharing::new();
    sharing.begin();
    for n in 1..=2 {
        outlet.turn().expect("vez").give(frame(n, n == 1));
    }
    assert!(waits(&outlet, 60 * MS));
    assert_eq!(now(&sharing, false), None);
    // Sair um quadro libera uma vez.
    assert!(matches!(now(&sharing, true), Some(Shared::Frame(_))));
    let until = Instant::now() + 5 * Duration::from_secs(1);
    let given = outlet.turn().expect("vez");
    assert!(Instant::now() < until);
    drop(given);
}

#[test]
fn a_cadencia_pedida_e_o_limite() {
    let (sharing, outlet) = Sharing::new();
    sharing.begin();
    sharing.tune(Quality {
        rate: 50,
        ..Quality::FULL
    });
    let start = Instant::now();
    for n in 0..11 {
        let turn = outlet.turn().expect("vez");
        assert_eq!(turn.quality.rate, 50);
        turn.give(frame(n, n == 0));
        assert_eq!(numbers(&sharing), [n]);
    }
    // Dois saem logo, e os outros nove esperam 20 ms cada.
    let elapsed = start.elapsed();
    assert!(elapsed >= 175 * MS, "{elapsed:?}");
}

#[test]
fn a_pausa_descarta_o_que_nao_saiu_e_a_volta_comeca_de_novo() {
    let (sharing, outlet) = Sharing::new();
    sharing.begin();
    outlet.turn().expect("vez").give(frame(1, true));
    let late = outlet.turn().expect("vez");
    sharing.pause();
    late.give(frame(2, false));
    assert_eq!(now(&sharing, true), None);
    let less = Quality {
        bitrate: 500_000,
        rate: 30,
        pixels: 1_280 * 720,
    };
    sharing.tune(less);
    let turns = [outlet.turn(), outlet.turn()].map(|t| t.expect("vez"));
    let asked = turns.each_ref().map(|t| (t.key, t.quality));
    assert_eq!(asked, [(true, less), (false, less)]);
    drop(turns);

    sharing.pause();
    assert!(waits(&outlet, 30 * MS));
    // Quem assiste pedir um quadro novo não acaba com a pausa.
    sharing.refresh();
    assert!(waits(&outlet, 30 * MS));
}

#[test]
fn encerrar_solta_a_captura_e_descarta_o_que_sobrou() {
    let (sharing, outlet) = Sharing::new();
    sharing.begin();
    let late = outlet.turn().expect("vez");
    outlet.turn().expect("vez").give(frame(1, true));
    let waiting = {
        let outlet = outlet.clone();
        thread::spawn(move || outlet.turn().is_none())
    };
    thread::sleep(20 * MS);
    drop(sharing);
    assert!(waiting.join().expect("captura"));
    late.give(frame(2, false));
    assert!(outlet.turn().is_none());
}

#[test]
fn o_primeiro_motivo_do_fim_vale_e_sumir_e_falhar() {
    let (sharing, outlet) = Sharing::new();
    outlet.end(End::Cancelled);
    outlet.end(End::Failed);
    drop(outlet);
    assert_eq!(now(&sharing, true), Some(Shared::Ended(End::Cancelled)));
    assert_eq!(now(&sharing, true), None);

    let (sharing, outlet) = Sharing::new();
    sharing.begin();
    let copy = outlet.clone();
    outlet.turn().expect("vez").give(frame(1, true));
    drop(outlet);
    assert!(matches!(now(&sharing, true), Some(Shared::Frame(_))));
    drop(copy);
    assert_eq!(now(&sharing, true), Some(Shared::Ended(End::Failed)));
}

#[test]
fn quem_espera_e_acordado_por_quadro_e_por_fim() {
    struct Count(AtomicUsize);
    impl Wake for Count {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Relaxed);
        }
    }
    let (sharing, outlet) = Sharing::new();
    sharing.begin();
    let count = Arc::new(Count(AtomicUsize::new(0)));
    let waker = Waker::from(count.clone());
    let poll = |room| {
        let mut next = pin!(sharing.next(room));
        next.as_mut().poll(&mut Context::from_waker(&waker))
    };
    assert!(poll(true).is_pending());
    outlet.turn().expect("vez").give(frame(1, true));
    assert_eq!(count.0.load(Relaxed), 1);
    assert!(poll(true).is_ready());
    assert!(poll(true).is_pending());
    outlet.end(End::SourceGone);
    assert_eq!(count.0.load(Relaxed), 2);
    assert!(poll(false).is_ready());
}

#[test]
fn o_tamanho_mantem_a_proporcao_e_cabe_no_limite() {
    let full = Quality::FULL.pixels;
    for (from, to) in [
        ((1_920, 1_080), (1_920, 1_080)),
        ((3_840, 2_160), (1_920, 1_080)),
        // Nunca aumenta.
        ((1_280, 720), (1_280, 720)),
        ((1_366, 768), (1_366, 768)),
        // Em pé e muito larga continuam com a mesma área.
        ((1_080, 1_920), (1_080, 1_920)),
        ((2_160, 3_840), (1_080, 1_920)),
        ((3_440, 1_440), (2_224, 930)),
        // Lados pares.
        ((1_365, 767), (1_364, 766)),
        ((1, 1), (2, 2)),
        ((0, 0), (2, 2)),
    ] {
        assert_eq!(fit(from.0, from.1, full), to, "{from:?}");
    }
    assert_eq!(fit(1_920, 1_080, 1_280 * 720), (1_280, 720));
    for (width, height) in [
        (2_560, 1_600),
        (5_120, 1_440),
        (3_024, 1_964),
        (7_680, 4_320),
    ] {
        let (w, h) = fit(width, height, full);
        assert!(w * h <= full && w % 2 == 0 && h % 2 == 0);
        let (before, after) = (
            f64::from(width) / f64::from(height),
            f64::from(w) / f64::from(h),
        );
        assert!(
            (before / after - 1.0).abs() < 0.004,
            "{width}×{height}: {w}×{h}"
        );
        // O limite do H.264 no nível 4.2, em blocos de 16 × 16.
        assert!(w.div_ceil(16) * h.div_ceil(16) <= 8_704);
    }
}
