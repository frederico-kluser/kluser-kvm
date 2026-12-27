//! Onde o ponteiro precisa cruzar para o controle começar.

/// Área de um monitor no espaço lógico do compositor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Zone {
    /// Canto esquerdo.
    pub x: i32,
    /// Topo.
    pub y: i32,
    /// Largura.
    pub width: u32,
    /// Altura.
    pub height: u32,
}

/// Extremos de uma barreira, os dois inclusivos: `(x1, y1, x2, y2)`.
pub type Line = (i32, i32, i32, i32);

/// Barreiras na borda direita da área de trabalho, uma por monitor que chega até ela.
///
/// Uma borda só mantém a instrução simples, e a direita foge dos cantos ativos, que os desktops
/// comuns põem à esquerda. Bordas entre dois monitores não servem: o compositor as recusa.
pub fn right_edge(zones: &[Zone]) -> Vec<Line> {
    let right = |zone: &Zone| i64::from(zone.x) + i64::from(zone.width);
    let visible = || {
        zones
            .iter()
            .filter(|zone| zone.width > 0 && zone.height > 0)
    };
    let Some(edge) = visible().map(right).max() else {
        return Vec::new();
    };
    let line = |zone: &Zone| {
        let x = i32::try_from(edge).ok()?;
        let last = i64::from(zone.y) + i64::from(zone.height) - 1;
        Some((x, zone.y, x, i32::try_from(last).ok()?))
    };
    let mut lines: Vec<Line> = visible()
        .filter(|zone| right(zone) == edge)
        .filter_map(line)
        .collect();
    // Monitores espelhados ocupam a mesma área.
    lines.sort_unstable();
    lines.dedup();
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn zone(x: i32, y: i32, width: u32, height: u32) -> Zone {
        Zone {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn um_monitor_tem_uma_barreira_logo_depois_da_borda() {
        assert_eq!(
            right_edge(&[zone(0, 0, 1_920, 1_080)]),
            [(1_920, 0, 1_920, 1_079)]
        );
        assert!(right_edge(&[]).is_empty());
        assert!(right_edge(&[zone(0, 0, 0, 1_080), zone(0, 0, 1_920, 0)]).is_empty());
    }

    #[test]
    fn so_a_borda_externa_conta() {
        // Lado a lado, com alturas diferentes: a borda entre os dois não serve.
        let side_by_side = [zone(0, 0, 1_920, 1_080), zone(1_920, -200, 2_560, 1_440)];
        assert_eq!(right_edge(&side_by_side), [(4_480, -200, 4_480, 1_239)]);
        // Empilhados: os dois chegam à mesma borda.
        let stacked = [zone(0, 1_080, 1_920, 1_080), zone(0, 0, 1_920, 1_080)];
        assert_eq!(
            right_edge(&stacked),
            [(1_920, 0, 1_920, 1_079), (1_920, 1_080, 1_920, 2_159)]
        );
        // À esquerda da origem.
        let negative = [zone(-1_920, 0, 1_920, 1_080), zone(-800, -600, 800, 600)];
        assert_eq!(right_edge(&negative), [(0, -600, 0, -1), (0, 0, 0, 1_079)]);
    }

    #[test]
    fn espelhados_nao_repetem_e_valores_absurdos_nao_estouram() {
        let mirrored = [zone(0, 0, 800, 600), zone(0, 0, 800, 600)];
        assert_eq!(right_edge(&mirrored), [(800, 0, 800, 599)]);
        assert!(right_edge(&[zone(i32::MAX, 0, u32::MAX, 10)]).is_empty());
        assert!(right_edge(&[zone(0, i32::MAX, 10, u32::MAX)]).is_empty());
    }
}
