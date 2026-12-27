//! V01: a trilha de imagem só existe entre abrir e fechar, e não deixa nada para trás.

mod comum;

use std::sync::Arc;
use std::time::Duration;

use comum::Pair;
use kkvm_lab::Conditions;
use kkvm_media::{Coded, Format};
use kkvm_transport::{LinkEvent, Pace, TrackError};
use kkvm_wire::Lane;

const MS: Duration = Duration::from_millis(1);
const SECOND: Duration = Duration::from_secs(1);
const PACE: Pace = Pace {
    first: 12_000_000,
    most: 20_000_000,
};

/// Um quadro com cara de VP8: o primeiro bit diz se ele depende do anterior. O resto identifica o quadro.
fn vp8(pair: &Pair, number: u32, key: bool, size: usize) -> Coded {
    let mut bytes = vec![u8::from(!key)];
    bytes.extend(number.to_be_bytes());
    bytes.resize(size.max(bytes.len()), number as u8);
    Coded {
        key,
        at: pair.instant(),
        bytes: bytes.into(),
    }
}

fn number(frame: &Coded) -> u32 {
    u32::from_be_bytes(frame.bytes[1..5].try_into().expect("número"))
}

fn open(pair: &mut Pair, stream: u16, format: Format) {
    pair.act(|a, b, now| {
        a.watch(now, stream, format).expect("assiste");
        b.share(now, stream, format, PACE).expect("mostra");
    });
}

fn close(pair: &mut Pair) {
    pair.act(|a, b, now| {
        b.close_track(now);
        a.close_track(now);
    });
}

fn image_packets(pair: &Pair) -> (u64, u64) {
    (pair.a.image_packets, pair.b.image_packets)
}

#[test]
fn sem_ninguem_mostrando_a_tela_nao_sai_pacote_de_imagem() {
    let mut pair = Pair::with_video(1, Conditions::default());
    for _ in 0..100 {
        for lane in Lane::ALL {
            pair.send_a(lane, b"entrada").expect("envia");
            pair.send_b(lane, b"resposta").expect("envia");
        }
        pair.run(50 * MS);
    }
    assert_eq!(image_packets(&pair), (0, 0));
}

#[test]
fn quadros_de_qualquer_tamanho_chegam_inteiros_e_em_ordem() {
    let mut pair = Pair::with_video(2, Conditions::default());
    open(&mut pair, 1, Format::Vp8);
    let mut sent = Vec::new();
    for (n, size) in [60_000, 5, 1_150, 1_151, 20_000, 120_000, 900]
        .into_iter()
        .enumerate()
    {
        let frame = vp8(&pair, n as u32, n == 0, size);
        if !pair.show(&frame) {
            pair.run_until(SECOND, |p| p.b.count(&LinkEvent::Room) > 0);
            assert_eq!(pair.b.count(&LinkEvent::Room), 1, "quadro {n}");
            pair.b.log.clear();
        }
        sent.push(frame);
        pair.run(17 * MS);
    }
    pair.run(200 * MS);
    let received = pair.a.images();
    assert_eq!(received.len(), sent.len());
    for ((_, got, contiguous), sent) in received.iter().zip(&sent) {
        assert!(contiguous);
        assert_eq!((got.key, &got.bytes), (sent.key, &sent.bytes));
    }
}

/// As unidades de um quadro H.264, sem os códigos que as separam.
fn units(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut units: Vec<Vec<u8>> = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let rest = &bytes[at..];
        let code = [4, 3]
            .into_iter()
            .find(|n| rest.len() > *n && rest[..n - 1].iter().all(|b| *b == 0) && rest[n - 1] == 1);
        match code {
            Some(size) => {
                units.push(Vec::new());
                at += size;
            }
            None => {
                units.last_mut().expect("código inicial").push(rest[0]);
                at += 1;
            }
        }
    }
    units
}

#[test]
fn h264_leva_os_parametros_junto_do_quadro_que_comeca() {
    let mut pair = Pair::with_video(3, Conditions::default());
    open(&mut pair, 1, Format::H264);
    // SPS, PPS e um quadro completo, e depois um que depende dele em duas fatias.
    let start: &[&[u8]] = &[
        &[0x67, 0x64, 0, 0x2a, 0xac],
        &[0x68, 0xee, 0x3c],
        &[0x65; 4_000],
    ];
    let next: &[&[u8]] = &[&[0x41; 1_500], &[0x41; 700]];
    for (parts, key) in [(start, true), (next, false)] {
        let mut bytes = Vec::new();
        for part in parts {
            bytes.extend([0, 0, 0, 1]);
            bytes.extend(*part);
        }
        let frame = Coded {
            key,
            at: pair.instant(),
            bytes: bytes.into(),
        };
        pair.show(&frame);
        pair.run(20 * MS);
    }
    let received = pair.a.images();
    let parts: Vec<_> = received
        .iter()
        .map(|(_, f, _)| (f.key, units(&f.bytes)))
        .collect();
    let expected = |parts: &[&[u8]]| parts.iter().map(|p| p.to_vec()).collect::<Vec<_>>();
    assert_eq!(parts, [(true, expected(start)), (false, expected(next))]);
}

/// É por esse tempo que quem assiste sabe se um quadro é de antes ou de depois de um aviso da via confiável.
#[test]
fn cada_quadro_chega_com_o_tempo_com_que_saiu() {
    let mut pair = Pair::with_video(9, Conditions::default());
    assert_eq!(pair.b.link.last_shown(), 0);
    let mut before = 0;
    for stream in [1, 2] {
        open(&mut pair, stream, Format::Vp8);
        assert_eq!(pair.b.link.last_shown(), 0);
        let mut sent = Vec::new();
        for n in 0..20 {
            let mut frame = vp8(&pair, n, n == 0, 2_000);
            if n == 7 {
                // Uma captura que erra o próprio relógio não faz o tempo voltar.
                frame.at -= SECOND;
            }
            pair.show(&frame);
            let time = pair.b.link.last_shown();
            assert!(time > sent.last().copied().unwrap_or(0));
            sent.push(time);
            pair.run(17 * MS);
        }
        pair.run(200 * MS);
        let received = pair.a.timed_images();
        let times: Vec<_> = received.iter().map(|(_, time, ..)| *time).collect();
        assert_eq!(times, sent, "compartilhamento {stream}");
        before = before.max(sent.len());
        close(&mut pair);
        assert_eq!(pair.b.link.last_shown(), 0);
    }
    assert_eq!(before, 20);
}

#[test]
fn quem_assiste_pede_um_quadro_novo() {
    let mut pair = Pair::with_video(4, Conditions::default());
    open(&mut pair, 1, Format::Vp8);
    let frame = vp8(&pair, 0, true, 3_000);
    pair.show(&frame);
    pair.run(50 * MS);
    assert_eq!(pair.b.count(&LinkEvent::Refresh), 0);
    pair.act(|a, _, now| a.refresh(now));
    pair.run(100 * MS);
    assert_eq!(pair.b.count(&LinkEvent::Refresh), 1);
}

/// O critério do plano: ligar e desligar não acumula nada, e desligado volta a zero.
#[test]
fn cinquenta_vezes_nao_deixam_nada_para_tras() {
    let mut pair = Pair::with_video(5, Conditions::default());
    for stream in 1..=50 {
        open(&mut pair, stream, Format::Vp8);
        for n in 0..6 {
            let frame = vp8(&pair, n, n == 0, 9_000);
            pair.show(&frame);
            pair.run(17 * MS);
        }
        let numbers: Vec<_> = pair.a.images().iter().map(|(_, f, _)| number(f)).collect();
        assert_eq!(numbers, [0, 1, 2, 3, 4, 5], "compartilhamento {stream}");
        close(&mut pair);
        pair.run(100 * MS);
        let before = image_packets(&pair);
        pair.run(300 * MS);
        assert_eq!(image_packets(&pair), before, "compartilhamento {stream}");
    }
    pair.run(10 * SECOND);
    assert_eq!((pair.a.down(), pair.b.down()), (None, None));
    let before = image_packets(&pair);
    pair.run(10 * SECOND);
    assert_eq!(image_packets(&pair), before);
}

#[test]
fn o_que_chega_de_um_compartilhamento_encerrado_e_descartado() {
    let slow = Conditions {
        delay: 100 * MS,
        ..Conditions::default()
    };
    let mut pair = Pair::with_video(6, slow);
    open(&mut pair, 1, Format::Vp8);
    for n in 0..4 {
        let frame = vp8(&pair, 100 + n, n == 0, 5_000);
        pair.show(&frame);
        pair.run(17 * MS);
    }
    // Os quadros ainda estão na rede quando os dois lados passam ao próximo.
    assert!(pair.a.images().is_empty());
    close(&mut pair);
    open(&mut pair, 2, Format::Vp8);
    for n in 0..4 {
        let frame = vp8(&pair, 200 + n, n == 0, 5_000);
        pair.show(&frame);
        pair.run(17 * MS);
    }
    pair.run(SECOND);
    let numbers: Vec<_> = pair.a.images().iter().map(|(_, f, _)| number(f)).collect();
    assert_eq!(numbers, [200, 201, 202, 203]);

    // Fechada só em quem assiste, também não aparece mais nada.
    let frame = vp8(&pair, 204, false, 5_000);
    pair.show(&frame);
    pair.act(|a, _, now| a.close_track(now));
    pair.run(SECOND);
    assert!(pair.a.images().is_empty());
}

#[test]
fn a_trilha_so_abre_no_lado_certo_com_permissao_e_numero_novo() {
    let mut pair = Pair::with_video(7, Conditions::default());
    let format = Format::H264;
    pair.act(|a, b, now| {
        assert_eq!(a.share(now, 1, format, PACE), Err(TrackError::NotAllowed));
        assert_eq!(b.watch(now, 1, format), Err(TrackError::NotAllowed));
        assert_eq!(a.watch(now, 0, format), Err(TrackError::Repeated));
        assert_eq!(a.watch(now, 2, format), Ok(()));
        a.close_track(now);
        assert_eq!(a.watch(now, 2, format), Err(TrackError::Repeated));
        assert_eq!(a.watch(now, 1, format), Err(TrackError::Repeated));
        assert_eq!(a.watch(now, u16::MAX, format), Ok(()));
    });
    let mut pair = Pair::connected(7, Conditions::default());
    pair.act(|a, b, now| {
        assert_eq!(a.watch(now, 1, format), Err(TrackError::NotAllowed));
        assert_eq!(b.share(now, 1, format, PACE), Err(TrackError::NotAllowed));
        // Sem trilha, mostrar e pedir não fazem nada.
        let frame = Coded {
            key: true,
            at: now,
            bytes: Arc::new([0]),
        };
        assert!(b.show(now, &frame));
        a.refresh(now);
    });
    pair.run(SECOND);
    assert_eq!(image_packets(&pair), (0, 0));
}

/// Perder pacotes não mistura quadros: ou o quadro chega inteiro, ou a falta dele é avisada.
#[test]
fn com_perda_cada_quadro_chega_inteiro_ou_a_falta_e_avisada() {
    for (seed, loss) in [(1, 0.01), (2, 0.03), (3, 0.10)] {
        let bad = Conditions {
            loss,
            delay: 10 * MS,
            jitter: 10 * MS,
            ..Conditions::default()
        };
        let mut pair = Pair::with_video(seed, bad);
        open(&mut pair, 1, Format::Vp8);
        let count = 300;
        for n in 0..count {
            let frame = vp8(&pair, n, n == 0, 6_000);
            pair.show(&frame);
            pair.run(17 * MS);
        }
        pair.run(2 * SECOND);
        let received = pair.a.images();
        let mut next = 0;
        for (_, frame, contiguous) in &received {
            let n = number(frame);
            assert_eq!(frame.bytes.len(), 6_000);
            assert!(frame.bytes[5..].iter().all(|b| *b == n as u8), "quadro {n}");
            assert!(n >= next, "{n} depois de {next}");
            assert!(n == next || !contiguous, "falta antes de {n} sem aviso");
            next = n + 1;
        }
        let share = received.len() as f64 / f64::from(count);
        assert!(share > 0.95, "perda {loss}: chegaram {share:.2}");
    }
}

/// Uma rede menor do que a imagem não acumula atraso: quem mostra fica sabendo que não cabe outro quadro.
#[test]
fn a_rede_estreita_segura_a_origem_e_e_medida() {
    let narrow = Conditions {
        delay: 5 * MS,
        bandwidth: Some(3_000_000),
        queue: 300 * MS,
        ..Conditions::default()
    };
    let mut pair = Pair::with_video(8, narrow);
    open(&mut pair, 1, Format::Vp8);
    let (mut room, mut n, mut late) = (true, 0, Vec::new());
    for turn in 0..1_200 {
        room |= pair.b.count(&LinkEvent::Room) > 0;
        pair.b.log.retain(|(_, e)| *e != LinkEvent::Room);
        if room {
            // Doze megabits por segundo, se todos coubessem.
            let frame = vp8(&pair, n, n == 0, 25_000);
            n += 1;
            room = pair.show(&frame);
        }
        pair.run(17 * MS);
        if turn > 600 {
            let now = pair.instant();
            late.extend(pair.a.images().iter().map(|(_, f, _)| now - f.at));
        }
    }
    let budget = pair.b.log.iter().rev().find_map(|(_, e)| match e {
        LinkEvent::Budget(bits) => Some(*bits),
        _ => None,
    });
    let budget = budget.expect("medida");
    assert!((1_000_000..4_500_000).contains(&budget), "{budget}");
    // Cerca de quinze quadros por segundo cabem, e não os sessenta pedidos.
    assert!((100..600).contains(&n), "{n} quadros");
}

/// Faz o papel de um codificador que segue as estimativas, a sessenta quadros por segundo.
struct Encoder {
    rate: u32,
    shown: u32,
}

impl Encoder {
    /// Trabalha por um tempo. Devolve a vazão e a maior estimativa avisada.
    fn run(&mut self, pair: &mut Pair, time: Duration) -> (u64, u32) {
        let (start, before) = (pair.now(), pair.b.link.counters().bytes_sent);
        let (mut room, mut most) = (true, 0);
        while pair.now() - start < time {
            for (_, event) in pair.b.log.drain(..) {
                match event {
                    LinkEvent::Room => room = true,
                    LinkEvent::Budget(bits) => self.rate = bits,
                    _ => {}
                }
            }
            most = most.max(self.rate);
            if room {
                let frame = vp8(pair, self.shown, self.shown == 0, self.rate as usize / 480);
                self.shown += 1;
                room = pair.show(&frame);
            }
            pair.run(17 * MS);
        }
        let sent = pair.b.link.counters().bytes_sent - before;
        (sent * 8 / time.as_secs(), most)
    }
}

/// Um relay tem teto. A imagem fica abaixo dele enquanto o caminho passa por ali, e volta ao normal depois.
#[test]
fn o_teto_do_caminho_vale_para_a_trilha_aberta_e_para_a_proxima() {
    const LIMIT: u32 = 4_000_000;
    let mut pair = Pair::with_video(9, Conditions::default());
    let mut encoder = Encoder {
        rate: PACE.first,
        shown: 0,
    };
    let under = |(sent, most): (u64, u32)| {
        assert!(sent < u64::from(LIMIT) * 6 / 5, "{sent} bits por segundo");
        assert!(most <= LIMIT, "avisou {most}");
    };
    open(&mut pair, 1, Format::Vp8);
    let (free, _) = encoder.run(&mut pair, 4 * SECOND);
    assert!(free > u64::from(LIMIT) * 2, "{free}");

    // O aviso vem na hora, sem esperar uma medição.
    pair.act(|_, b, now| b.limit_images(now, Some(LIMIT)));
    assert!(pair.b.count(&LinkEvent::Budget(LIMIT)) > 0);
    under(encoder.run(&mut pair, 5 * SECOND));

    // A trilha seguinte já nasce com ele. Quem mostra não sabe disso até a primeira medição.
    close(&mut pair);
    encoder = Encoder {
        rate: LIMIT,
        shown: 0,
    };
    open(&mut pair, 2, Format::Vp8);
    under(encoder.run(&mut pair, 5 * SECOND));

    pair.act(|_, b, now| b.limit_images(now, None));
    let (again, _) = encoder.run(&mut pair, 5 * SECOND);
    assert!(again > u64::from(LIMIT) * 2, "{again}");
}
