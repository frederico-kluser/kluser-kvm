use super::*;

// De codificadores de placa, já com as cores e a ordem: 1920 × 1080 e 640 × 360.
const HD: &str = "2764002aac1314501e0089f966a0202020f0804258";
const SMALL: &str = "2764001eac1314240a02ff966a0202020f08042260";
// De outro, em 1280 × 720, com tempo, sem cores, com dois quadros fora de ordem e bytes que evitam um marcador.
const OTHER: &str = "6764001facd9405005bb0110000003001000000303c0f1831960";

fn bytes(hex: &str) -> Vec<u8> {
    let digit = |at| u8::from_str_radix(&hex[at..at + 2], 16).expect("hexadecimal");
    (0..hex.len()).step_by(2).map(digit).collect()
}

const BT709: Colors = Colors {
    matrix: Matrix::Bt709,
    full: false,
};

#[test]
fn um_cabecalho_que_ja_diz_tudo_nao_muda() {
    for (hex, level, width, height) in [(HD, 42, 1_920, 1_080), (SMALL, 30, 640, 360)] {
        let original = bytes(hex);
        for paint in [false, true] {
            let (copy, info) = tidy(&original, paint).unwrap();
            assert_eq!(copy, original);
            let expected = Info {
                profile: 100,
                level,
                width,
                height,
                colors: BT709,
                reordered: Some(0),
            };
            assert_eq!(info, expected);
        }
    }
}

#[test]
fn a_ordem_e_as_cores_passam_a_ser_ditas() {
    let original = bytes(OTHER);
    let (ordered, info) = tidy(&original, false).unwrap();
    assert_eq!((info.width, info.height), (1_280, 720));
    assert_eq!((info.reordered, info.colors), (Some(2), BT709));
    let (again, info) = tidy(&ordered, false).unwrap();
    assert_eq!(again, ordered);
    assert_eq!(info.reordered, Some(0));
    // Sem pedir, as cores continuam por dizer. Com o pedido, ficam ditas de verdade.
    let told = |unit: &[u8]| {
        let body = unescape(&unit[1..]);
        let mut copy = Copy {
            from: Reader::new(&body),
            to: Writer::default(),
        };
        let _ = sequence(&mut copy, false);
        copy.to.finish().len()
    };
    let (painted, _) = tidy(&original, true).unwrap();
    assert!(told(&painted) > told(&ordered));
    let (same, info) = tidy(&painted, false).unwrap();
    assert_eq!((same, info.colors), (painted, BT709));
}

/// Um SPS montado campo a campo, com o que a tabela de opções pede.
#[derive(Clone, Copy, Default)]
struct Built {
    profile: u32,
    chroma: u32,
    lists: bool,
    cycle: bool,
    interlaced: bool,
    crop: Option<[u32; 4]>,
    vui: bool,
    colors: Option<[u32; 2]>,
    buffer: bool,
    blocks: (u32, u32),
}

fn build(from: Built) -> Vec<u8> {
    let mut to = Writer::default();
    to.fixed(from.profile, 8);
    to.fixed(0, 8);
    to.fixed(31, 8);
    to.variable(0);
    if from.profile == 100 || from.profile == 244 {
        to.variable(from.chroma);
        if from.chroma == 3 {
            to.fixed(0, 1);
        }
        to.variable(0);
        to.variable(0);
        to.fixed(0, 1);
        to.fixed(from.lists.into(), 1);
        if from.lists {
            for list in 0..if from.chroma == 3 { 12 } else { 8 } {
                // A primeira lista tem todos os valores, a segunda para no começo e as outras não vêm.
                to.fixed(u32::from(list < 2), 1);
                match list {
                    // O 8 inicial mais 1, e depois sempre a mesma.
                    0 => (0..16).for_each(|at| to.variable(u32::from(at == 0))),
                    // Menos 8 dá zero, que encerra a lista.
                    1 => to.variable(16),
                    _ => {}
                }
            }
        }
    }
    to.variable(4);
    if from.cycle {
        to.variable(1);
        to.fixed(0, 1);
        for value in [3, 4, 2, 5, 6] {
            to.variable(value);
        }
    } else {
        to.variable(0);
        to.variable(2);
    }
    to.variable(3);
    to.fixed(0, 1);
    to.variable(from.blocks.0 - 1);
    to.variable(from.blocks.1 - 1);
    to.fixed(u32::from(!from.interlaced), 1);
    if from.interlaced {
        to.fixed(1, 1);
    }
    to.fixed(1, 1);
    to.fixed(from.crop.is_some().into(), 1);
    for side in from.crop.into_iter().flatten() {
        to.variable(side);
    }
    to.fixed(from.vui.into(), 1);
    if from.vui {
        to.fixed(1, 1);
        to.fixed(255, 8);
        to.fixed(0x0001_0001, 32);
        to.fixed(3, 2);
        to.fixed(from.colors.is_some().into(), 1);
        if let Some([matrix, full]) = from.colors {
            to.fixed(5, 3);
            to.fixed(full, 1);
            to.fixed(1, 1);
            for part in [9, 9, matrix] {
                to.fixed(part, 8);
            }
        }
        to.fixed(1, 1);
        to.variable(1);
        to.variable(1);
        to.fixed(1, 1);
        to.fixed(1, 32);
        to.fixed(120, 32);
        to.fixed(1, 1);
        to.fixed(from.buffer.into(), 1);
        if from.buffer {
            to.variable(1);
            to.fixed(0x44, 8);
            for _ in 0..2 {
                to.variable(4_000);
                to.variable(500);
                to.fixed(1, 1);
            }
            to.fixed(0xFFFFF, 20);
        }
        to.fixed(0, 1);
        if from.buffer {
            to.fixed(0, 1);
        }
        to.fixed(1, 1);
        to.fixed(0, 1);
    }
    let mut unit = vec![0x67];
    escape(&to.finish(), &mut unit);
    unit
}

#[test]
fn cada_opcao_do_formato_e_atravessada() {
    let plain = Built {
        profile: 66,
        blocks: (40, 23),
        ..Built::default()
    };
    let high = Built {
        profile: 100,
        chroma: 1,
        ..plain
    };
    let told = Built {
        vui: true,
        colors: Some([9, 1]),
        ..high
    };
    let cases = [
        (plain, (640, 368)),
        (high, (640, 368)),
        (
            Built {
                crop: Some([1, 2, 0, 4]),
                ..high
            },
            (634, 360),
        ),
        // Entrelaçado: cada linha de blocos vale duas, e cada sobra também.
        (
            Built {
                interlaced: true,
                crop: Some([0, 0, 0, 2]),
                ..high
            },
            (640, 728),
        ),
        (
            Built {
                profile: 244,
                chroma: 3,
                crop: Some([1, 0, 0, 3]),
                ..high
            },
            (639, 365),
        ),
        (
            Built {
                lists: true,
                ..high
            },
            (640, 368),
        ),
        (
            Built {
                cycle: true,
                ..high
            },
            (640, 368),
        ),
        (told, (640, 368)),
        (
            Built {
                buffer: true,
                ..told
            },
            (640, 368),
        ),
        (
            Built {
                colors: None,
                ..told
            },
            (640, 368),
        ),
    ];
    for (number, (built, size)) in cases.into_iter().enumerate() {
        let unit = build(built);
        let (copy, before) = tidy(&unit, false).unwrap_or_else(|| panic!("caso {number}"));
        assert_eq!((before.width, before.height), size, "caso {number}");
        assert_eq!(before.reordered, None, "caso {number}");
        let (painted, _) = tidy(&unit, true).unwrap();
        for (unit, colors) in [(copy, before.colors), (painted, BT709)] {
            let (again, after) = tidy(&unit, false).unwrap();
            assert_eq!(again, unit, "caso {number}");
            let expected = Info {
                colors,
                reordered: Some(0),
                ..before
            };
            assert_eq!(after, expected, "caso {number}");
        }
    }
}

#[test]
fn a_matriz_vem_do_cabecalho_ou_do_costume() {
    let colors = |colors, rows| {
        let unit = build(Built {
            profile: 100,
            chroma: 1,
            vui: true,
            colors,
            blocks: (80, rows),
            ..Built::default()
        });
        tidy(&unit, false).unwrap().1.colors
    };
    let (sd, hd) = (Matrix::Bt601, Matrix::Bt709);
    // Com 44 linhas de blocos são 704 pixels de altura, e com 45, 720.
    for (told, rows, matrix, full) in [
        (Some([1, 0]), 44, hd, false),
        (Some([1, 1]), 45, hd, true),
        (Some([6, 0]), 45, sd, false),
        (Some([5, 1]), 45, sd, true),
        (Some([2, 1]), 44, sd, true),
        (Some([2, 0]), 45, hd, false),
        (None, 44, sd, false),
        (None, 45, hd, false),
    ] {
        assert_eq!(colors(told, rows), Colors { matrix, full }, "{told:?}");
    }
}

#[test]
fn cortado_ou_estragado_nunca_derruba() {
    for hex in [HD, SMALL, OTHER] {
        let whole = bytes(hex);
        for length in 0..whole.len() {
            let _ = tidy(&whole[..length], true);
        }
        for (at, bit) in (0..whole.len()).flat_map(|at| (0..8).map(move |bit| (at, bit))) {
            let mut wrong = whole.clone();
            wrong[at] ^= 1 << bit;
            if let Some((_, info)) = tidy(&wrong, true) {
                assert!(info.width > 0 && info.height > 0, "{hex}, {at}, {bit}");
            }
        }
    }
    for byte in 0..=255 {
        let _ = tidy(&[byte; 64], false);
    }
}

#[test]
fn os_bytes_que_evitam_um_marcador_vao_e_voltam() {
    for plain in [
        &[0, 0, 0, 0, 0][..],
        &[0, 0, 1],
        &[0, 0, 3, 0, 0, 3],
        &[1, 0, 0, 2, 0, 0, 4],
    ] {
        let mut safe = Vec::new();
        escape(plain, &mut safe);
        assert!(
            !safe
                .windows(3)
                .any(|bytes| bytes[..2] == [0, 0] && bytes[2] < 3)
        );
        assert_eq!(unescape(&safe), plain);
    }
}
