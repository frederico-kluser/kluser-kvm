//! Cena sintética para conferir uma imagem que passou por captura, compressão, rede e janela.
//!
//! São 16 × 9 quadrados de uma cor só. Cada canto tem a sua, então uma imagem virada, espelhada ou cortada
//! não passa. As barras acusam troca de canais, de matriz e de faixa de valores. No meio há um número, que diz
//! qual quadro está à vista, e o complemento dele, que acusa dois quadros misturados.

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

/// A cena em BGRA, de cima para baixo e sem sobra no fim das linhas.
pub fn bgra(size: (u32, u32), number: u32) -> Vec<u8> {
    let (width, height) = size;
    let line = |row: u32| (0..width).map(move |x| pixel(x, row, size, number));
    (0..height)
        .flat_map(line)
        .flat_map(|[r, g, b]| [b, g, r, 255])
        .collect()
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
