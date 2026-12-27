//! P02: vetores de bytes, limites e ausência de alocação.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::collections::BTreeSet;

use kkvm_wire::*;
use proptest::prelude::*;

/// Conta alocações apenas da thread corrente, para não medir as dos outros testes.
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

fn hex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    digits
        .chunks(2)
        .map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap(), 16).unwrap())
        .collect()
}

fn lines(text: &'static str) -> impl Iterator<Item = Vec<&'static str>> {
    text.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| l.split(';').map(str::trim).collect())
}

fn valid(name: &str) -> Packet {
    let row = lines(include_str!("../../../fixtures/wire/validos.txt"))
        .find(|r| r[0] == name)
        .unwrap_or_else(|| panic!("vetor {name} ausente"));
    Packet::decode(&hex(row[1])).unwrap()
}

#[test]
fn vetores_validos_ida_e_volta() {
    let mut kinds = BTreeSet::new();
    for row in lines(include_str!("../../../fixtures/wire/validos.txt")) {
        let bytes = hex(row[1]);
        let packet = Packet::decode(&bytes).unwrap_or_else(|e| panic!("{}: {e}", row[0]));
        assert_eq!(packet.encode().unwrap().as_slice(), bytes, "{}", row[0]);
        kinds.insert(bytes[1]);
    }
    assert_eq!(kinds.len(), 12, "ao menos um vetor por tipo de corpo");
}

#[test]
fn vetores_tem_o_significado_documentado() {
    let relative = Anchor::Relative {
        motion_seq: 51,
        total_x: 420 * SUBPIXEL,
        total_y: -1,
    };
    assert_eq!(
        valid("tecla-cedilha-desce"),
        Packet {
            generation: 2,
            seq: 9,
            body: Body::Key {
                anchor: relative,
                key: KeyUsage::keyboard(0x33),
                phase: Phase::Down
            },
        }
    );
    assert_eq!(
        valid("botao-1-sobe-absoluto").body,
        Body::Button {
            anchor: Anchor::Absolute {
                motion_seq: 52,
                geometry: 3,
                monitor: 1,
                x: 1 << 31,
                y: u32::MAX
            },
            button: 1,
            phase: Phase::Up,
        }
    );
    assert_eq!(
        valid("movimento-relativo-470").body,
        Body::MotionRelative {
            edge: 9,
            total_x: 470 * SUBPIXEL,
            total_y: 0
        }
    );
    let Body::Scroll { dx, dy, unit, .. } = valid("rolagem-um-entalhe-baixo").body else {
        panic!("deveria ser rolagem")
    };
    assert_eq!((dx, dy, unit), (0, -WHEEL_NOTCH, ScrollUnit::Notch120));
    let Body::Geometry {
        geometry,
        count,
        monitor,
    } = valid("geometria-segundo-monitor-a-esquerda").body
    else {
        panic!("deveria ser geometria")
    };
    assert_eq!(
        (geometry, count, monitor.index, monitor.x),
        (3, 2, 1, -1920)
    );
    assert_eq!(
        (monitor.width, monitor.height, monitor.scale_milli),
        (1920, 1080, 1250)
    );
    let left = Area {
        x: -1920,
        y: 0,
        width: 1920,
        height: 1080,
    };
    let (h264, vp8) = (true, true);
    for (name, step) in [
        ("video-pedido", VideoStep::Ask(Formats { h264, vp8 })),
        (
            "video-mostra-monitor-a-esquerda",
            VideoStep::Show(Showing {
                stream: 1,
                format: Format::H264,
                // Vinte segundos depois de a trilha abrir.
                after: 1_800_000,
                area: Some(left),
            }),
        ),
        (
            "video-mostra-sem-lugar",
            VideoStep::Show(Showing {
                stream: 2,
                format: Format::Vp8,
                after: 0,
                area: None,
            }),
        ),
        ("video-pronto", VideoStep::Ready { stream: 1 }),
        (
            "video-fim-por-falha",
            VideoStep::End {
                stream: 1,
                why: VideoEnd::Failed,
            },
        ),
    ] {
        assert_eq!(valid(name).body, Body::Video(step), "{name}");
    }
}

#[test]
fn vetores_invalidos_sao_recusados_com_o_motivo_certo() {
    for row in lines(include_str!("../../../fixtures/wire/invalidos.txt")) {
        let error = Packet::decode(&hex(row[2])).expect_err(row[0]);
        let name = match error {
            WireError::Truncated => "Truncated",
            WireError::Length => "Length",
            WireError::Version(_) => "Version",
            WireError::UnknownKind(_) => "UnknownKind",
            WireError::Optional(_) => "Optional",
            WireError::Value => "Value",
        };
        assert_eq!(name, row[1], "{}", row[0]);
        assert_eq!(error.is_ignorable(), row[1] == "Optional", "{}", row[0]);
    }
}

#[test]
fn todo_prefixo_de_um_pacote_valido_e_recusado() {
    for row in lines(include_str!("../../../fixtures/wire/validos.txt")) {
        let bytes = hex(row[1]);
        for cut in 0..bytes.len() {
            assert!(
                Packet::decode(&bytes[..cut]).is_err(),
                "{} cortado em {cut}",
                row[0]
            );
        }
    }
}

#[test]
fn valor_fora_do_contrato_nao_e_codificado() {
    let anchor = Anchor::Relative {
        motion_seq: 0,
        total_x: 0,
        total_y: 0,
    };
    let bad = [
        Body::Button {
            anchor,
            button: 0,
            phase: Phase::Down,
        },
        Body::Key {
            anchor,
            key: KeyUsage { page: 1, usage: 4 },
            phase: Phase::Down,
        },
        Body::Scroll {
            anchor,
            dx: MAX_SCROLL + 1,
            dy: 0,
            unit: ScrollUnit::Notch120,
        },
        Body::MotionRelative {
            edge: 0,
            total_x: MAX_TOTAL + 1,
            total_y: 0,
        },
        Body::Pulse(Pulse::default()),
        Body::Video(VideoStep::Ready { stream: 0 }),
        Body::Video(VideoStep::Show(Showing {
            stream: 1,
            format: Format::H264,
            after: 0,
            area: Some(Area {
                x: 0,
                y: 0,
                width: 1920,
                height: 0,
            }),
        })),
    ];
    for body in bad {
        assert_eq!(
            Packet {
                generation: 1,
                seq: 1,
                body
            }
            .encode()
            .unwrap_err(),
            WireError::Value
        );
    }
}

#[test]
fn codec_nao_aloca_por_pacote() {
    let packets: Vec<Packet> = lines(include_str!("../../../fixtures/wire/validos.txt"))
        .map(|r| Packet::decode(&hex(r[1])).unwrap())
        .collect();
    let before = ALLOCS.with(Cell::get);
    let mut total = 0usize;
    for _ in 0..1_000 {
        for packet in &packets {
            let encoded = packet.encode().unwrap();
            total += Packet::decode(&encoded).unwrap().seq as usize;
        }
    }
    assert!(total > 0);
    assert_eq!(
        ALLOCS.with(Cell::get) - before,
        0,
        "o caminho por evento não pode alocar"
    );
}

#[test]
fn registro_de_depuracao_nao_mostra_conteudo() {
    let text = format!("{:?}", valid("tecla-cedilha-desce").encode().unwrap());
    assert_eq!(text, "Encoded(38 bytes)");
}

fn anchor() -> impl Strategy<Value = Anchor> {
    let total = -MAX_TOTAL..=MAX_TOTAL;
    prop_oneof![
        (any::<u32>(), total.clone(), total).prop_map(|(motion_seq, total_x, total_y)| {
            Anchor::Relative {
                motion_seq,
                total_x,
                total_y,
            }
        }),
        (
            any::<u32>(),
            any::<u16>(),
            0..MAX_MONITORS,
            any::<u32>(),
            any::<u32>()
        )
            .prop_map(|(motion_seq, geometry, monitor, x, y)| Anchor::Absolute {
                motion_seq,
                geometry,
                monitor,
                x,
                y
            }),
    ]
}

fn video() -> impl Strategy<Value = VideoStep> {
    let stream = 1..=u16::MAX;
    let format = prop_oneof![Just(Format::H264), Just(Format::Vp8)];
    let why = prop_oneof![
        Just(VideoEnd::Stopped),
        Just(VideoEnd::Revoked),
        Just(VideoEnd::NoFormat),
        Just(VideoEnd::Failed),
    ];
    let (origin, size) = (-(1i32 << 20)..=1 << 20, 1u32..=1 << 16);
    let area = (origin.clone(), origin, size.clone(), size);
    let area = area.prop_map(|(x, y, width, height)| Area {
        x,
        y,
        width,
        height,
    });
    prop_oneof![
        any::<(bool, bool)>().prop_map(|(h264, vp8)| VideoStep::Ask(Formats { h264, vp8 })),
        (stream.clone(), format, any::<u32>(), prop::option::of(area)).prop_map(
            |(stream, format, after, area)| {
                VideoStep::Show(Showing {
                    stream,
                    format,
                    after,
                    area,
                })
            }
        ),
        stream
            .clone()
            .prop_map(|stream| VideoStep::Ready { stream }),
        (stream, why).prop_map(|(stream, why)| VideoStep::End { stream, why }),
    ]
}

fn body() -> impl Strategy<Value = Body> {
    let phase = prop_oneof![Just(Phase::Down), Just(Phase::Up)];
    let scroll = -MAX_SCROLL..=MAX_SCROLL;
    prop_oneof![
        (anchor(), 1u16..=0xE7, phase.clone()).prop_map(|(anchor, u, phase)| Body::Key {
            anchor,
            key: KeyUsage::keyboard(u),
            phase
        }),
        (anchor(), 1..=MAX_BUTTON, phase).prop_map(|(anchor, button, phase)| Body::Button {
            anchor,
            button,
            phase
        }),
        (anchor(), scroll.clone(), scroll).prop_map(|(anchor, dx, dy)| Body::Scroll {
            anchor,
            dx,
            dy,
            unit: ScrollUnit::Subpixel
        }),
        (any::<u32>(), -MAX_TOTAL..=MAX_TOTAL, -MAX_TOTAL..=MAX_TOTAL).prop_map(
            |(edge, total_x, total_y)| Body::MotionRelative {
                edge,
                total_x,
                total_y
            }
        ),
        (1..=u64::MAX, any::<u64>(), any::<u32>()).prop_map(|(nonce, echo, n)| Body::Pulse(
            Pulse {
                nonce,
                echo,
                echo_delay_us: n,
                sync_seen: n,
                edge_applied: n,
                motion_applied: n
            }
        )),
        video().prop_map(Body::Video),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 4_000, ..ProptestConfig::default() })]

    #[test]
    fn ida_e_volta(generation: u32, seq: u32, body in body()) {
        let packet = Packet { generation, seq, body };
        let encoded = packet.encode().unwrap();
        prop_assert!(encoded.len() <= MAX_PACKET);
        prop_assert_eq!(Packet::decode(&encoded).unwrap(), packet);
    }

    /// Bytes arbitrários, inclusive com cabeçalho plausível, nunca causam pânico. O que for aceito
    /// tem uma única representação.
    #[test]
    fn bytes_arbitrarios_nao_causam_panico(mut bytes in prop::collection::vec(any::<u8>(), 0..300), plausible: bool) {
        if plausible && bytes.len() >= HEADER_LEN {
            bytes[0] = VERSION;
            bytes[1] %= 0x34;
            let len = (bytes.len() - HEADER_LEN) as u16;
            bytes[2..4].copy_from_slice(&len.to_le_bytes());
        }
        if let Ok(packet) = Packet::decode(&bytes) {
            let encoded = packet.encode().unwrap();
            prop_assert_eq!(encoded.as_slice(), &bytes[..]);
        }
    }
}
