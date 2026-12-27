//! A memória em que o processo deixa cada imagem decodificada e de onde a janela a desenha.
//!
//! Ela é dividida em lugares do mesmo tamanho. A janela diz em qual lugar pôr cada imagem, e só reaproveita um
//! depois que ninguém mais olha para ele.

use kkvm_media::Layout;

/// Um lugar está na janela, outro a caminho dela e outro sendo preenchido. O quarto dá folga.
pub const COUNT: usize = 4;

/// Bytes de um lugar: a maior imagem do nível 4.2 do H.264, com 8.704 blocos de 16 × 16.
pub const SIZE: usize = 8_704 * 16 * 16 * 3 / 2;

/// Começo de cada plano dentro do lugar e bytes por linha dele, sem sobra entre as linhas. `None` se a imagem
/// não cabe.
pub fn plan(layout: Layout, width: u32, height: u32) -> Option<Vec<(usize, usize)>> {
    let mut end = 0_usize;
    let mut planes = Vec::with_capacity(layout.planes());
    for plane in 0..layout.planes() {
        let (row, rows) = layout.size(plane, width, height);
        planes.push((end, row));
        end = row.checked_mul(rows)?.checked_add(end)?;
    }
    (width > 0 && height > 0 && end <= SIZE).then_some(planes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_planos_ficam_um_depois_do_outro() {
        let nv12 = plan(Layout::Nv12, 1_920, 1_080);
        assert_eq!(nv12, Some(vec![(0, 1_920), (1_920 * 1_080, 1_920)]));
        let (y, color) = (1_920 * 1_080, 960 * 540);
        let i420 = plan(Layout::I420, 1_920, 1_080);
        assert_eq!(i420, Some(vec![(0, 1_920), (y, 960), (y + color, 960)]));
        // Lados ímpares arredondam a cor para cima.
        let odd = plan(Layout::I420, 5, 3);
        assert_eq!(odd, Some(vec![(0, 5), (15, 3), (21, 3)]));
    }

    #[test]
    fn so_cabe_o_que_o_nivel_permite() {
        // 8.704 blocos: 128 × 68.
        assert!(plan(Layout::Nv12, 128 * 16, 68 * 16).is_some());
        assert!(plan(Layout::Nv12, 128 * 16, 68 * 16 + 2).is_none());
        assert!(plan(Layout::I420, u32::MAX, u32::MAX).is_none());
        assert!(plan(Layout::I420, 0, 100).is_none());
    }
}
