//! Provas rápidas de que uma placa de vídeo comprime e abre direito, antes de confiar nela.

use kkvm_media::{Layout, Picture};

/// Blocos de uma cor só em cada lado do quadro de ensaio.
const BLOCKS: u32 = 8;
/// Diferença aceita no meio de um bloco. As cores de blocos vizinhos diferem mais do que isto.
const TOLERANCE: u8 = 12;

/// Luz e cor (Y, U e V) de um bloco do quadro de ensaio `number`.
fn block(column: u32, row: u32, number: u32) -> [u8; 3] {
    let value = |base: u32, step: u32, count: u32, seed: u32| (base + step * (seed % count)) as u8;
    [
        value(32, 24, 8, column * 3 + row * 5 + number * 2),
        value(64, 32, 5, column + row * 2 + number),
        value(64, 32, 5, column * 2 + row + number * 3),
    ]
}

/// Um quadro de ensaio em NV12, com todas as linhas de luz antes das de cor e sem sobras.
pub fn card((width, height): (u32, u32), number: u32) -> Vec<u8> {
    let at = move |x: u32, y: u32| block(x * BLOCKS / width, y * BLOCKS / height, number);
    let light = (0..height).flat_map(|y| (0..width).map(move |x| at(x, y)[0]));
    let color = (0..height / 2).flat_map(|y| {
        (0..width / 2).flat_map(move |x| {
            let [_, u, v] = at(x * 2, y * 2);
            [u, v]
        })
    });
    light.chain(color).collect()
}

/// Se a imagem é o quadro de ensaio `number`.
pub fn shows(picture: &Picture, number: u32) -> bool {
    if picture.layout != Layout::Nv12 {
        return false;
    }
    let (light, color) = (picture.planes.plane(0), picture.planes.plane(1));
    (0..BLOCKS * BLOCKS).all(|n| {
        let (column, row) = (n % BLOCKS, n / BLOCKS);
        let x = ((column * 2 + 1) * picture.width / (BLOCKS * 2)) as usize;
        let y = ((row * 2 + 1) * picture.height / (BLOCKS * 2)) as usize;
        let pair = y / 2 * color.stride + x / 2 * 2;
        let seen = [
            light.bytes[y * light.stride + x],
            color.bytes[pair],
            color.bytes[pair + 1],
        ];
        let expected = block(column, row, number);
        let near = |(a, b): (&u8, &u8)| a.abs_diff(*b) <= TOLERANCE;
        seen.iter().zip(&expected).all(near)
    })
}

/// Se duas imagens são a mesma, byte a byte. O H.264 não dá liberdade a quem o abre.
pub fn is_same(one: &Picture, other: &Picture) -> bool {
    let about = |p: &Picture| (p.width, p.height, p.layout, p.colors);
    about(one) == about(other)
        && (0..one.layout.planes()).all(|index| {
            let (length, rows) = one.layout.size(index, one.width, one.height);
            let (a, b) = (one.planes.plane(index), other.planes.plane(index));
            (0..rows).all(|row| {
                let line = |stride: usize| row * stride..row * stride + length;
                a.bytes[line(a.stride)] == b.bytes[line(b.stride)]
            })
        })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use kkvm_media::{Colors, Matrix};

    use super::*;

    const SIZE: (u32, u32) = (320, 180);

    /// O quadro como um decodificador o mostraria, com sobras no fim das linhas.
    fn picture(nv12: &[u8], (width, height): (u32, u32), stride: usize) -> Picture {
        let plane = |bytes: &[u8]| {
            let mut out = Vec::new();
            for line in bytes.chunks_exact(width as usize) {
                out.extend(line);
                out.resize(out.len() + stride - line.len(), 0xEE);
            }
            (out, stride)
        };
        let (light, color) = nv12.split_at((width * height) as usize);
        Picture {
            width,
            height,
            layout: Layout::Nv12,
            colors: Colors {
                matrix: Matrix::Bt709,
                full: false,
            },
            planes: Arc::new(vec![plane(light), plane(color)]),
        }
    }

    #[test]
    fn o_quadro_de_ensaio_se_reconhece() {
        for size in [SIZE, (640, 360), (1920, 1080), (1080, 1920)] {
            let stride = size.0 as usize + 64;
            for number in 0..4 {
                let seen = picture(&card(size, number), size, stride);
                assert!(shows(&seen, number), "{size:?}, {number}");
                assert!(
                    !shows(&seen, number + 1),
                    "o anterior não passa pelo seguinte"
                );
            }
        }
    }

    #[test]
    fn erros_de_uma_placa_nao_passam() {
        let good = card(SIZE, 1);
        let area = (SIZE.0 * SIZE.1) as usize;
        let check = |bytes: &[u8]| shows(&picture(bytes, SIZE, SIZE.0 as usize), 1);
        assert!(check(&good));
        let black = [vec![16; area], vec![128; area / 2]].concat();
        assert!(!check(&black), "imagem preta");
        let gray = [&good[..area], &vec![128; area / 2]].concat();
        assert!(!check(&gray), "sem cor");
        let mut swapped = good.clone();
        swapped[area..]
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .for_each(|pair| pair.swap(0, 1));
        assert!(!check(&swapped), "U e V trocados");
        let mut fallen = good.clone();
        fallen[..area].reverse();
        assert!(!check(&fallen), "de cabeça para baixo");
        let mut shifted = good.clone();
        shifted.rotate_right(SIZE.0 as usize / 2);
        assert!(!check(&shifted), "linhas fora do lugar");
        let noisy: Vec<u8> = good.iter().map(|byte| byte + 6).collect();
        assert!(check(&noisy), "a compressão muda um pouco");
    }

    #[test]
    fn iguais_so_quando_cada_byte_e_igual() {
        let bytes = card(SIZE, 2);
        let one = picture(&bytes, SIZE, 320);
        assert!(
            is_same(&one, &picture(&bytes, SIZE, 384)),
            "as sobras não contam"
        );
        for place in [0, 57_599, 57_600, bytes.len() - 1] {
            let mut other = bytes.clone();
            other[place] ^= 1;
            assert!(!is_same(&one, &picture(&other, SIZE, 320)), "byte {place}");
        }
        let mut other = picture(&bytes, SIZE, 320);
        other.colors.full = true;
        assert!(!is_same(&one, &other));
        let mut other = picture(&bytes, SIZE, 320);
        other.height -= 2;
        assert!(!is_same(&one, &other));
    }
}
