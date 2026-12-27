//! Qual monitor está sendo mostrado, entre os que o compositor descreve.

use kkvm_media::Area;

/// Um monitor ligado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Output {
    /// Número dele no compositor, que não muda enquanto ele está ligado.
    pub id: u32,
    /// Onde ele fica, nas unidades do ponteiro.
    pub area: Area,
}

/// Se os dois são o mesmo lugar, fora um arredondamento.
fn agree(one: Area, other: Area) -> bool {
    let sides = |area: Area| {
        [
            i64::from(area.x),
            i64::from(area.y),
            area.width.into(),
            area.height.into(),
        ]
    };
    let mut pairs = sides(one).into_iter().zip(sides(other));
    pairs.all(|(one, other)| (one - other).abs() <= 1)
}

/// O monitor que ocupa este lugar. Com dois no mesmo lugar, espelhados, ou nenhum, não dá para saber qual é.
pub fn find(outputs: &[Output], area: Area) -> Option<u32> {
    let mut found = outputs.iter().filter(|output| agree(output.area, area));
    match (found.next(), found.next()) {
        (Some(output), None) => Some(output.id),
        _ => None,
    }
}

/// Se uma imagem deste tamanho pode ser deste monitor, pela proporção. Meio pixel de cada lado se perde quando
/// a escala não é inteira.
pub fn fits((width, height): (u32, u32), area: Area) -> bool {
    let [w, h, wide, high] = [width, height, area.width, area.height].map(i64::from);
    (w * high - h * wide).abs() <= 2 * (wide + high)
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn area(x: i32, y: i32, width: u32, height: u32) -> Area {
        Area {
            x,
            y,
            width,
            height,
        }
    }

    const LEFT: Area = area(-1_920, 0, 1_920, 1_080);
    const MAIN: Area = area(0, 0, 1_707, 1_067);

    #[test]
    fn so_um_monitor_no_lugar_serve() {
        let outputs = [Output { id: 7, area: LEFT }, Output { id: 9, area: MAIN }];
        assert_eq!(find(&outputs, LEFT), Some(7));
        assert_eq!(find(&outputs, area(0, 0, 1_706, 1_067)), Some(9));
        assert_eq!(find(&outputs, area(0, 0, 1_705, 1_067)), None);
        assert_eq!(find(&outputs, area(0, 0, 1_920, 1_080)), None);
        assert_eq!(find(&[], MAIN), None);
        let mirrored = [Output { id: 7, area: MAIN }, Output { id: 9, area: MAIN }];
        assert_eq!(find(&mirrored, MAIN), None);
    }

    #[test]
    fn a_proporcao_denuncia_uma_imagem_de_outro_formato() {
        // Escala de 1,5 em 2560 × 1600, arredondada.
        assert!(fits((2_560, 1_600), MAIN));
        assert!(fits((1_920, 1_080), LEFT));
        assert!(!fits((1_080, 1_920), LEFT));
        assert!(!fits((1_920, 1_200), LEFT));
    }
}
