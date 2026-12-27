//! Da tela para o formato do codificador.

use kkvm_media::fit;
use windows::Win32::Graphics::Direct3D11::{D3D11_BIND_SHADER_RESOURCE, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
};

use super::*;

const FULL: u32 = 1_920 * 1_080;

fn convert(gpu: &Gpu, plan: Plan, screen: &ID3D11Texture2D) -> Picture {
    let mut converter = Converter::new(gpu, plan).expect("conversor");
    converter.draw(gpu, screen).expect("desenho");
    seen(gpu, converter.image())
}

/// Uma imagem de `size` pixels, com a cor que `color` dá a cada um, em RGB de 0 a 255.
fn painted(gpu: &Gpu, size: Size, color: impl Fn(u32, u32) -> [u8; 3]) -> ID3D11Texture2D {
    let bytes: Vec<u8> = (0..size.0 * size.1)
        .flat_map(|n| {
            let [r, g, b] = color(n % size.0, n / size.0);
            [b, g, r, 255]
        })
        .collect();
    let data = Some((&bytes[..], size.0 * 4));
    let format = DXGI_FORMAT_B8G8R8A8_UNORM;
    gpu.texture(size, format, D3D11_BIND_SHADER_RESOURCE, data)
        .expect("textura")
}

/// Cores sem ordem, mas sempre as mesmas.
fn noise(x: u32, y: u32) -> [u8; 3] {
    let mut seed = (x + 1).wrapping_mul(0x9E37_79B1) ^ (y + 1).wrapping_mul(0x85EB_CA77);
    [(); 3].map(|()| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed >> 11) as u8
    })
}

/// Luz e cor de uma cor, pela definição da BT.709 com faixa de 16 a 235.
fn yuv([r, g, b]: [f64; 3]) -> [f64; 3] {
    let [r, g, b] = [r, g, b].map(|value| value / 255.0);
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    [
        16.0 + 219.0 * y,
        128.0 + 224.0 * (b - y) / 1.8556,
        128.0 + 224.0 * (r - y) / 1.5748,
    ]
}

/// Média de cores, cada uma com um peso.
fn mean(colors: impl Iterator<Item = ([u8; 3], f64)>) -> [f64; 3] {
    let (mut sum, mut total) = ([0.0; 3], 0.0);
    for (color, weight) in colors {
        for (sum, value) in sum.iter_mut().zip(color) {
            *sum += f64::from(value) * weight;
        }
        total += weight;
    }
    sum.map(|sum| sum / total)
}

/// Compara uma imagem com `expected`, que dá a luz de cada pixel e a cor de cada par. Devolve o maior erro.
fn worst(
    picture: &Picture,
    light: impl Fn(u32, u32) -> f64,
    color: impl Fn(u32, u32) -> [f64; 2],
) -> f64 {
    let (first, second) = (picture.planes.plane(0), picture.planes.plane(1));
    let mut worst: f64 = 0.0;
    for (x, y) in (0..picture.height).flat_map(|y| (0..picture.width).map(move |x| (x, y))) {
        let value = first.bytes[y as usize * first.stride + x as usize];
        worst = worst.max((f64::from(value) - light(x, y)).abs());
        if x % 2 == 0 && y % 2 == 0 {
            let at = y as usize / 2 * second.stride + x as usize;
            for (value, expected) in second.bytes[at..at + 2].iter().zip(color(x / 2, y / 2)) {
                worst = worst.max((f64::from(*value) - expected).abs());
            }
        }
    }
    worst
}

#[test]
fn a_cena_sai_certa_em_qualquer_tamanho() {
    let gpu = Gpu::open().expect("placa");
    let sizes = [
        (1920, 1080),
        (2560, 1440),
        (3840, 2160),
        (5120, 1440),
        (1080, 1920),
        (1366, 768),
        (1365, 767),
        (800, 600),
        (640, 360),
    ];
    for (n, size) in (0x5A17_0001..).zip(sizes) {
        for pixels in [FULL, 1_280 * 720] {
            let to = fit(size.0, size.1, pixels);
            let plan = Plan { to, ..plain(size) };
            let picture = convert(&gpu, plan, &screenshot(&gpu, size, n));
            assert_eq!((picture.width, picture.height), to);
            assert_eq!(number(&picture), Ok(n), "{size:?} em {to:?}");
        }
    }
}

/// Cada valor é o da definição, e a cor fica na coluna da esquerda de cada par, como o H.264 a espera.
#[test]
fn cada_valor_e_o_da_bt709() {
    let gpu = Gpu::open().expect("placa");
    let size = (96, 54);
    let picture = convert(&gpu, plain(size), &painted(&gpu, size, noise));
    let light = |x, y| yuv(noise(x, y).map(f64::from))[0];
    let color = |x: u32, y: u32| {
        let near = [(-1, 0.25), (0, 0.5), (1, 0.25)];
        let around = near.into_iter().flat_map(|(dx, weight)| {
            let column = (x * 2).saturating_add_signed(dx);
            [0, 1].map(|row| (noise(column, y * 2 + row), weight))
        });
        let [_, u, v] = yuv(mean(around));
        [u, v]
    };
    let worst = worst(&picture, light, color);
    report(format_args!("conversão: maior erro {worst:.2} de 255"));
    assert!(worst < 1.1, "{worst}");
}

/// Ao reduzir pela metade, cada pixel é a média exata dos quatro que ele substitui: nada é pulado.
#[test]
fn a_reducao_usa_todos_os_pixels() {
    let gpu = Gpu::open().expect("placa");
    let size = (128, 72);
    let plan = Plan {
        to: (64, 36),
        ..plain(size)
    };
    let picture = convert(&gpu, plan, &painted(&gpu, size, noise));
    let block = |x: u32, y: u32, columns: u32, rows: u32| {
        let all = (0..columns).flat_map(move |dx| (0..rows).map(move |dy| (x + dx, y + dy)));
        yuv(mean(all.map(|(x, y)| (noise(x, y), 1.0))))
    };
    let light = |x, y| block(x * 2, y * 2, 2, 2)[0];
    let first = picture.planes.plane(0);
    let worst = (0..36_u32)
        .flat_map(|y| (0..64_u32).map(move |x| (x, y)))
        .map(|(x, y)| {
            let value = first.bytes[y as usize * first.stride + x as usize];
            (f64::from(value) - light(x, y)).abs()
        })
        .fold(0.0, f64::max);
    assert!(worst < 1.1, "{worst}");
    // Uma grade de um pixel vira um cinza só, sem listras.
    let grid = |x: u32, y: u32| [if (x + y).is_multiple_of(2) { 255 } else { 0 }; 3];
    let picture = convert(&gpu, plan, &painted(&gpu, size, grid));
    let seen = picture.planes.plane(0);
    assert!(
        seen.bytes[..64].iter().all(|y| y.abs_diff(126) <= 1),
        "{:?}",
        &seen.bytes[..8]
    );
}

/// Uma janela menor que a textura da captura: o que sobra não entra na imagem.
#[test]
fn so_a_parte_com_imagem_e_usada() {
    let gpu = Gpu::open().expect("placa");
    let (from, texture) = ((640, 360), (700, 500));
    let magenta = |x, y| match x < from.0 && y < from.1 {
        true => scene::pixel(x, y, from, 0x1234),
        false => [255, 0, 255],
    };
    let screen = painted(&gpu, texture, magenta);
    for to in [(640, 360), (480, 270), (320, 180), (160, 90)] {
        let plan = Plan {
            from,
            texture,
            to,
            white: None,
        };
        let picture = convert(&gpu, plan, &screen);
        assert_eq!(number(&picture), Ok(0x1234), "{to:?}");
        // A última coluna e a última linha são das cores da cena, sem nada do que sobra.
        let clean = convert(
            &gpu,
            Plan { to, ..plain(from) },
            &screenshot(&gpu, from, 0x1234),
        );
        let edge = |picture: &Picture| {
            let right = (0..to.1).map(|y| (to.0 - 1, y));
            let bottom = (0..to.0).map(|x| (x, to.1 - 1));
            right
                .chain(bottom)
                .map(|(x, y)| picture.rgb(x, y))
                .collect::<Vec<_>>()
        };
        let far = |(a, b): (&[u8; 3], &[u8; 3])| a.iter().zip(b).any(|(a, b)| a.abs_diff(*b) > 6);
        let (seen, expected) = (edge(&picture), edge(&clean));
        assert!(!seen.iter().zip(&expected).any(far), "{to:?}");
    }
}

/// Um número de 16 bits com vírgula, como as telas HDR usam. Só para valores comuns.
fn half(value: f32) -> u16 {
    if value < 6.2e-5 {
        return 0;
    }
    let bits = value.to_bits();
    let exponent = (bits >> 23) as i32 - 127 + 15;
    ((exponent as u32) << 10 | bits >> 13 & 0x3FF) as u16
}

/// Em HDR a luz vem linear e o branco comum não é 1. O resultado é o mesmo de uma tela comum, e o que brilha mais
/// que o branco vira branco.
#[test]
fn hdr_vira_a_mesma_imagem() {
    let gpu = Gpu::open().expect("placa");
    let size = (640, 360);
    for white in [1.0, 2.5, 6.0] {
        let linear = |value: u8| {
            let value = f32::from(value) / 255.0;
            let light = match value <= 0.040_45 {
                true => value / 12.92,
                false => ((value + 0.055) / 1.055).powf(2.4),
            };
            light * white
        };
        // Os brancos da cena brilham quatro vezes mais que o branco comum.
        let bright = |value: u8| match value {
            255 => half(linear(value) * 4.0),
            _ => half(linear(value)),
        };
        let bytes: Vec<u8> = (0..size.0 * size.1)
            .flat_map(|n| {
                let color = scene::pixel(n % size.0, n / size.0, size, 77);
                let is_white = color == [255; 3];
                let [r, g, b] = color.map(|v| if is_white { bright(v) } else { half(linear(v)) });
                [r, g, b, half(1.0)].into_iter().flat_map(u16::to_le_bytes)
            })
            .collect();
        let format = DXGI_FORMAT_R16G16B16A16_FLOAT;
        let data = Some((&bytes[..], size.0 * 8));
        let screen = gpu
            .texture(size, format, D3D11_BIND_SHADER_RESOURCE, data)
            .expect("textura");
        for to in [size, (480, 270)] {
            let plan = Plan {
                to,
                white: Some(white),
                ..plain(size)
            };
            let picture = convert(&gpu, plan, &screen);
            assert_eq!(number(&picture), Ok(77), "branco em {white}, {to:?}");
        }
        let plan = Plan {
            white: Some(white * 2.0),
            ..plain(size)
        };
        let dark = convert(&gpu, plan, &screen);
        assert!(number(&dark).is_err(), "o branco errado escurece a imagem");
    }
}

/// O codificador ainda pode estar lendo uma imagem quando a próxima é desenhada.
#[test]
fn a_imagem_anterior_continua_inteira() {
    let gpu = Gpu::open().expect("placa");
    let size = (640, 360);
    let mut converter = Converter::new(&gpu, plain(size)).expect("conversor");
    let mut draw = |n| {
        converter
            .draw(&gpu, &screenshot(&gpu, size, n))
            .expect("desenho");
        converter.image().clone()
    };
    let mut before = draw(1);
    for n in 2..8 {
        let now = draw(n);
        assert_eq!(number(&seen(&gpu, &before)), Ok(n - 1));
        assert_eq!(number(&seen(&gpu, &now)), Ok(n));
        before = now;
    }
}
