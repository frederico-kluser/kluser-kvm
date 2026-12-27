//! Unidades de um quadro H.264, nas duas formas em que ele anda: com marcadores entre elas (Annex B), como
//! na conexão, e com o tamanho antes de cada uma, como no sistema.

/// Marcador antes de uma unidade. Ocupa o mesmo que o tamanho que ele substitui.
pub(crate) const MARK: [u8; 4] = [0, 0, 0, 1];
/// Parâmetros da sequência.
pub(crate) const SPS: u8 = 7;
/// Parâmetros da imagem.
pub(crate) const PPS: u8 = 8;

/// Tipo de uma unidade.
pub(crate) fn kind(unit: &[u8]) -> u8 {
    unit.first().map_or(0, |head| head & 0x1F)
}

/// Se a unidade tem pedaços da imagem.
pub(crate) fn is_slice(unit: &[u8]) -> bool {
    matches!(kind(unit), 1 | 5)
}

/// Unidades de um quadro com marcadores.
pub(crate) fn units(bytes: &[u8]) -> impl Iterator<Item = &[u8]> + Clone {
    let next = |bytes: &[u8]| bytes.windows(3).position(|three| three == [0, 0, 1]);
    let mut rest = next(bytes).map(|at| &bytes[at + 3..]);
    std::iter::from_fn(move || {
        let start = rest?;
        let end = next(start);
        rest = end.map(|at| &start[at + 3..]);
        let unit = &start[..end.unwrap_or(start.len())];
        // Uma unidade nunca termina em zero: o que sobra é do marcador seguinte, que pode ter quatro bytes.
        let last = unit.iter().rposition(|byte| *byte != 0);
        Some(&unit[..last.map_or(0, |last| last + 1)])
    })
    .filter(|unit| !unit.is_empty())
}

/// Troca o tamanho antes de cada unidade por um marcador. Falso se os tamanhos não fecham com os bytes.
#[must_use]
pub(crate) fn mark(mut sized: &mut [u8]) -> bool {
    while !sized.is_empty() {
        let Some((length, rest)) = sized.split_first_chunk_mut() else {
            return false;
        };
        let unit = u32::from_be_bytes(*length) as usize;
        *length = MARK;
        let Some((_, rest)) = rest.split_at_mut_checked(unit) else {
            return false;
        };
        sized = rest;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sized(units: &[&[u8]]) -> Vec<u8> {
        let with_length = |unit: &&[u8]| [&(unit.len() as u32).to_be_bytes(), *unit].concat();
        units.iter().flat_map(with_length).collect()
    }

    #[test]
    fn um_quadro_do_sistema_vira_unidades_marcadas() {
        let slices: [&[u8]; 2] = [&[0x65, 1, 0, 0, 3, 1], &[0x41, 9]];
        let mut bytes = sized(&slices);
        assert!(mark(&mut bytes));
        assert!(bytes.starts_with(&[0, 0, 0, 1, 0x65, 1]));
        assert_eq!(units(&bytes).collect::<Vec<_>>(), slices);
        assert!(units(&bytes).all(is_slice));
    }

    #[test]
    fn marcadores_de_tres_e_quatro_bytes_valem_o_mesmo() {
        let bytes = [
            0, 0, 1, 0x67, 7, 0, 0, 0, 1, 0x68, 8, 0, 0, 1, 0x65, 5, 0, 0, 0,
        ];
        let expected: [&[u8]; 3] = [&[0x67, 7], &[0x68, 8], &[0x65, 5]];
        assert_eq!(units(&bytes).collect::<Vec<_>>(), expected);
        assert_eq!(units(&bytes).map(kind).collect::<Vec<_>>(), [SPS, PPS, 5]);
    }

    #[test]
    fn bytes_sem_unidades_nao_viram_quadro() {
        for bytes in [
            &[][..],
            &[0],
            &[0, 0, 1],
            &[0, 0, 0, 1, 0, 0, 1],
            &[1, 2, 3, 4],
        ] {
            assert_eq!(units(bytes).count(), 0, "{bytes:?}");
        }
    }

    #[test]
    fn tamanhos_que_nao_fecham_sao_recusados() {
        assert!(mark(&mut []));
        assert!(!mark(&mut [0, 0, 0]));
        assert!(!mark(&mut [0, 0, 0, 2, 0x65]));
        assert!(!mark(&mut [0xFF, 0xFF, 0xFF, 0xFF, 0x65]));
        assert!(!mark(&mut [0, 0, 0, 1, 0x65, 0, 0]));
    }
}
