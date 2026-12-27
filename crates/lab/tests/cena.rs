//! A cena só é aceita inteira, na posição e nas cores certas.

use kkvm_lab::scene::{Clip, picture, pixel, read};
use kkvm_media::{Colors, Layout, Matrix};

const SIZE: (u32, u32) = (640, 360);
const NUMBER: u32 = 0x9ABC_DEF1;

/// Cor de cada ponto de uma imagem.
type Look<'a> = &'a dyn Fn(u32, u32) -> [u8; 3];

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
    let wrong: [(&str, Look<'_>); 5] = [
        ("espelhada", &|x, y| at(width - 1 - x, y)),
        ("de cabeça para baixo", &|x, y| at(x, height - 1 - y)),
        ("cortada", &|x, y| at(x * 7 / 8, y)),
        ("com canais trocados", &|x, y| {
            let [r, g, b] = at(x, y);
            [b, g, r]
        }),
        // A metade de baixo ainda é a do quadro anterior.
        ("com dois quadros", &|x, y| {
            let old = y >= height * 4 / 9;
            pixel(x, y, SIZE, NUMBER - u32::from(old))
        }),
    ];
    for (what, wrong) in wrong {
        assert!(read(SIZE, wrong).is_err(), "{what}");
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
        let mut picture = picture(SIZE, NUMBER, layout, colors);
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
