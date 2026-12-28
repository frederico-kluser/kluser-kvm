//! Cena sintética para conferir uma imagem que passou por captura, compressão, rede e janela.
//!
//! São 16 × 9 quadrados de uma cor só. Cada canto tem a sua, então uma imagem virada, espelhada ou cortada
//! não passa. As barras acusam troca de canais, de matriz e de faixa de valores. No meio há um número, que diz
//! qual quadro está à vista, e o complemento dele, que acusa dois quadros misturados.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use kkvm_media::{Colors, Layout, Matrix, Picture};

/// Quadrados por linha e por coluna.
const GRID: (u32, u32) = (16, 9);
/// Diferença aceita em cada canal, por causa da compressão. Trocar a faixa de 16 a 235 pela de 0 a 255 muda
/// o preto em 16.
const TOLERANCE: u8 = 14;

const BLACK: [u8; 3] = [0; 3];
const WHITE: [u8; 3] = [255; 3];
const GRAY: [u8; 3] = [128; 3];

/// Cor de um quadrado no quadro `number`.
fn cell(column: u32, row: u32, number: u32) -> [u8; 3] {
    match (row, column) {
        (0, 0) => [255, 0, 0],
        (0, 15) => [0, 255, 0],
        (8, 0) => [0, 0, 255],
        (8, 15) => WHITE,
        // Do preto ao branco, sem os extremos.
        (0, _) => [(column * 16) as u8; 3],
        // Todas as combinações dos três canais, em um quarto e três quartos.
        (8, _) => [column & 1, column & 2, column & 4].map(|bit| if bit == 0 { 64 } else { 192 }),
        (2..=5, _) => {
            let bit = number >> (column + 16 * (row & 1)) & 1 == 1;
            let straight = row < 4;
            if bit == straight { WHITE } else { BLACK }
        }
        _ => GRAY,
    }
}

/// Cor de um pixel da cena, em RGB, de cima para baixo.
pub fn pixel(x: u32, y: u32, (width, height): (u32, u32), number: u32) -> [u8; 3] {
    cell(x * GRID.0 / width, y * GRID.1 / height, number)
}

/// Tamanho da fonte de ensaio em 1080p.
pub const FULL_HD: (u32, u32) = (1920, 1080);

/// Cena em BGRA para 1080p, com faixas móveis opcionais.
/// Preencher uma linha de cada bloco e copiar
/// as demais evita recalcular dois milhões de cores a cada quadro.
pub fn paint_full(bytes: &mut [u8], number: u32, motion: Option<u32>) {
    assert_eq!(bytes.len(), (FULL_HD.0 * FULL_HD.1 * 4) as usize);
    const CELL: usize = 120;
    const STRIDE: usize = 16 * CELL * 4;
    for (row, band) in bytes
        .as_chunks_mut::<{ STRIDE * CELL }>()
        .0
        .iter_mut()
        .enumerate()
    {
        let (start, rest) = band.split_at_mut(STRIDE);
        for (col, block) in start
            .as_chunks_mut::<{ CELL * 4 }>()
            .0
            .iter_mut()
            .enumerate()
        {
            let [r, g, b] = pixel((col * CELL) as u32, (row * CELL) as u32, FULL_HD, number);
            for pixel in block.as_chunks_mut::<4>().0 {
                pixel.copy_from_slice(&[b, g, r, 255]);
            }
        }
        for line in rest.as_chunks_mut::<STRIDE>().0 {
            line.copy_from_slice(start);
        }
        let Some(index) = motion else { continue };
        // Faixas em movimento acima e abaixo do centro que guarda o número.
        // Cada faixa tem um padrão novo. Assim a compressão tem trabalho
        // contínuo, mesmo quando dois números consecutivos diferem pouco.
        for (part, strip) in band
            .as_chunks_mut::<{ STRIDE * 8 }>()
            .0
            .iter_mut()
            .enumerate()
        {
            if (1..14).contains(&part) {
                continue;
            }
            let (top, remaining) = strip.split_at_mut(STRIDE);
            let mut state = index
                .wrapping_mul(12347)
                .wrapping_add((row * 15 + part) as u32);
            for block in top.as_chunks_mut::<{ 4 * 24 }>().0 {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                let value = (state >> 24) as u8;
                for pixel in block.as_chunks_mut::<4>().0 {
                    *pixel = [value, value, value, 255];
                }
            }
            for line in remaining.as_chunks_mut::<STRIDE>().0 {
                line.copy_from_slice(top);
            }
        }
    }
}

/// A cena em BGRA, de cima para baixo e sem sobra no fim das linhas.
pub fn bgra(size: (u32, u32), number: u32) -> Vec<u8> {
    let (width, height) = size;
    let line = |row: u32| (0..width).map(move |x| pixel(x, row, size, number));
    (0..height)
        .flat_map(line)
        .flat_map(|[r, g, b]| [b, g, r, 255])
        .collect()
}

/// A cena como um decodificador a entregaria: com esta disposição, estas cores e uma sobra no fim das linhas.
pub fn picture(size: (u32, u32), number: u32, layout: Layout, colors: Colors) -> Picture {
    let (width, height) = size;
    let (red, blue) = match colors.matrix {
        Matrix::Bt601 => (0.299, 0.114),
        Matrix::Bt709 => (0.212_6, 0.072_2),
    };
    // Quanto do alcance de um byte a luz e a cor ocupam, e onde o preto começa.
    let (range, spread, black) = match colors.full {
        true => (1.0, 1.0, 0.0),
        false => (219.0 / 255.0, 224.0 / 255.0, 16.0),
    };
    let yuv = |x: u32, y: u32| {
        let [r, g, b] = pixel(x, y, size, number).map(f64::from);
        let light = red * r + (1.0 - red - blue) * g + blue * b;
        let u = (b - light) / (2.0 - 2.0 * blue);
        let v = (r - light) / (2.0 - 2.0 * red);
        [
            light * range + black,
            u * spread + 128.0,
            v * spread + 128.0,
        ]
        .map(|value| value.round() as u8)
    };
    let plane = |plane: usize| {
        let (row, rows) = layout.size(plane, width, height);
        let stride = row + 24;
        let mut bytes = vec![0xAA; stride * rows];
        for (y, line) in (0..).zip(bytes.chunks_exact_mut(stride)) {
            for (x, byte) in (0..).zip(&mut line[..row]) {
                *byte = match (layout, plane) {
                    (_, 0) => yuv(x, y)[0],
                    (Layout::Nv12, _) => yuv(x & !1, y * 2)[1 + (x & 1) as usize],
                    (Layout::I420, _) => yuv(x * 2, y * 2)[plane],
                };
            }
        }
        (bytes, stride)
    };
    Picture {
        width,
        height,
        layout,
        colors,
        planes: Arc::new((0..layout.planes()).map(plane).collect::<Vec<_>>()),
    }
}

/// Confere uma imagem da cena e devolve o número dela, ou o que está errado. `rgb` dá a cor de um pixel.
pub fn read((width, height): (u32, u32), rgb: impl Fn(u32, u32) -> [u8; 3]) -> Result<u32, String> {
    // Média do miolo do quadrado: a borda se mistura com os vizinhos quando a imagem muda de tamanho.
    let color = |column: u32, row: u32| {
        let mut sum = [0; 3];
        for (dx, dy) in (6..=10).flat_map(|dx| (6..=10).map(move |dy| (dx, dy))) {
            let x = (column * 16 + dx) * width / (16 * GRID.0);
            let y = (row * 16 + dy) * height / (16 * GRID.1);
            for (sum, value) in sum.iter_mut().zip(rgb(x, y)) {
                *sum += u32::from(value);
            }
        }
        sum.map(|sum| (sum / 25) as u8)
    };
    let mut number = 0;
    for (column, row) in (0..16).flat_map(|column| [2, 3].map(|row| (column, row))) {
        let bit = u32::from(color(column, row)[1] >= 128);
        number |= bit << (column + 16 * (row & 1));
    }
    for (row, column) in (0..GRID.1).flat_map(|row| (0..GRID.0).map(move |column| (row, column))) {
        let (seen, expected) = (color(column, row), cell(column, row, number));
        let far = |(a, b): (&u8, &u8)| a.abs_diff(*b) > TOLERANCE;
        if seen.iter().zip(&expected).any(far) {
            return Err(format!(
                "coluna {column}, linha {row}: {seen:?}, e não {expected:?}"
            ));
        }
    }
    Ok(number)
}

/// Quadros comprimidos em um arquivo, para um sistema abrir o que outro produziu.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Clip(
    /// Cada quadro, na ordem, e se ele se decodifica sozinho.
    pub Vec<(bool, Vec<u8>)>,
);

/// Lê as amostras H.264 para os testes de interoperabilidade em cada sistema.
/// A remoção ou o truncamento de uma amostra precisa falhar nos três.
pub fn samples() -> impl Iterator<Item = (PathBuf, Clip)> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/video");
    let mut paths: Vec<_> = std::fs::read_dir(folder)
        .expect("amostras de vídeo")
        .map(|entry| entry.expect("arquivo").path())
        .filter(|path| path.extension().is_some_and(|kind| kind == "h264"))
        .collect();
    paths.sort();
    for name in ["linux.h264", "macos.h264", "windows.h264"] {
        assert!(
            paths.iter().any(|path| path.ends_with(name)),
            "falta {name}"
        );
    }
    paths.into_iter().map(|path| {
        let bytes = std::fs::read(&path).expect("arquivo de vídeo");
        let clip = Clip::from_bytes(&bytes).expect("arquivo inteiro");
        assert_eq!(clip.0.len(), 12, "{}", path.display());
        (path, clip)
    })
}

impl Clip {
    /// Para gravar.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for (key, frame) in &self.0 {
            out.push(u8::from(*key));
            out.extend((frame.len() as u32).to_le_bytes());
            out.extend(frame);
        }
        out
    }

    /// Lê o que [`Self::to_bytes`] gravou. `None` se o arquivo está incompleto.
    pub fn from_bytes(mut bytes: &[u8]) -> Option<Self> {
        let mut frames = Vec::new();
        while !bytes.is_empty() {
            let (head, rest) = bytes.split_first_chunk::<5>()?;
            let length = u32::from_le_bytes([head[1], head[2], head[3], head[4]]);
            let (frame, rest) = rest.split_at_checked(length as usize)?;
            frames.push((head[0] == 1, frame.to_vec()));
            bytes = rest;
        }
        Some(Self(frames))
    }
}
