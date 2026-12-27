//! A cena só é aceita inteira, na posição e nas cores certas.

use std::sync::Arc;

use kkvm_lab::scene::{Clip, pixel, read};
use kkvm_media::{Colors, Layout, Matrix, Picture};

const SIZE: (u32, u32) = (640, 360);
const NUMBER: u32 = 0x9ABC_DEF1;

#[test]
fn o_numero_volta_em_qualquer_tamanho() {
    for size in [
        (160, 90),
        (320, 180),
        (1_366, 768),
        (1_080, 1_920),
        (3_440, 1_440),
    ] {
        for number in [0, 1, NUMBER, u32::MAX] {
            assert_eq!(read(size, |x, y| pixel(x, y, size, number)), Ok(number));
        }
    }
}

#[test]
fn imagem_fora_do_lugar_nao_passa() {
    let (width, height) = SIZE;
    let at = |x, y| pixel(x, y, SIZE, NUMBER);
    let wrong: [(&str, &dyn Fn(u32, u32) -> [u8; 3]); 5] = [
        ("espelhada", &|x, y| at(width - 1 - x, y)),
        ("de cabeça para baixo", &|x, y| at(x, height - 1 - y)),
        ("cortada", &|x, y| at(x * 7 / 8, y)),
        ("com canais trocados", &|x, y| {
            let [r, g, b] = at(x, y);
            [b, g, r]
        }),
        // A metade de baixo ainda é a do quadro anterior.
        ("com dois quadros", &|x, y| {
            pixel(
                x,
                y,
                SIZE,
                if y < height * 4 / 9 {
                    NUMBER
                } else {
                    NUMBER - 1
                },
            )
        }),
    ];
    for (what, wrong) in wrong {
        assert!(read(SIZE, wrong).is_err(), "{what}");
    }
}

/// Uma imagem da cena, como um decodificador a entregaria.
fn picture(layout: Layout, colors: Colors) -> Picture {
    let (width, height) = SIZE;
    let (red, blue) = match colors.matrix {
        Matrix::Bt601 => (0.299, 0.114),
        Matrix::Bt709 => (0.2126, 0.0722),
    };
    let yuv = |x: u32, y: u32| {
        let [r, g, b] = pixel(x, y, SIZE, NUMBER).map(f64::from);
        let light = red * r + (1.0 - red - blue) * g + blue * b;
        let (u, v) = (
            (b - light) / (2.0 - 2.0 * blue),
            (r - light) / (2.0 - 2.0 * red),
        );
        if colors.full {
            [light, u + 128.0, v + 128.0]
        } else {
            [
                light * 219.0 / 255.0 + 16.0,
                u * 224.0 / 255.0 + 128.0,
                v * 224.0 / 255.0 + 128.0,
            ]
        }
        .map(|value| value.round() as u8)
    };
    let planes: Vec<_> = (0..layout.planes())
        .map(|plane| {
            let (row, rows) = layout.size(plane, width, height);
            // Decodificadores costumam deixar uma sobra no fim de cada linha.
            let stride = row + 24;
            let mut bytes = vec![0xAA; stride * rows];
            for (at, byte) in bytes.iter_mut().enumerate() {
                let (x, y) = ((at % stride) as u32, (at / stride) as u32);
                if x as usize >= row {
                    continue;
                }
                *byte = match (layout, plane) {
                    (_, 0) => yuv(x, y)[0],
                    (Layout::Nv12, _) => yuv(x & !1, y * 2)[1 + x as usize % 2],
                    (Layout::I420, _) => yuv(x * 2, y * 2)[plane],
                };
            }
            (bytes, stride)
        })
        .collect();
    Picture {
        width,
        height,
        layout,
        colors,
        planes: Arc::new(planes),
    }
}

#[test]
fn cores_so_voltam_com_a_matriz_e_a_faixa_certas() {
    let all = [Matrix::Bt601, Matrix::Bt709]
        .into_iter()
        .flat_map(|matrix| [false, true].map(|full| Colors { matrix, full }));
    for (layout, colors) in [Layout::Nv12, Layout::I420]
        .into_iter()
        .flat_map(|layout| all.clone().map(move |colors| (layout, colors)))
    {
        let mut picture = picture(layout, colors);
        for shown in all.clone() {
            picture.colors = shown;
            let result = read(SIZE, |x, y| picture.rgb(x, y));
            assert_eq!(
                result == Ok(NUMBER),
                shown == colors,
                "{colors:?} como {shown:?}: {result:?}"
            );
        }
    }
}

#[test]
fn arquivo_cortado_nao_e_lido_pela_metade() {
    let clip = Clip(vec![
        (true, vec![7; 300]),
        (false, Vec::new()),
        (false, vec![9; 5]),
    ]);
    let bytes = clip.to_bytes();
    assert_eq!(Clip::from_bytes(&bytes), Some(clip));
    assert_eq!(Clip::from_bytes(&bytes[..bytes.len() - 1]), None);
    assert_eq!(Clip::from_bytes(&[1, 0]), None);
}
