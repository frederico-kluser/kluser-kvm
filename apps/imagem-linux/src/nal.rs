//! As partes de um quadro H.264, cada uma depois de um marcador.

use crate::sps::{self, Info};

/// Vem antes de cada parte.
const MARK: [u8; 4] = [0, 0, 0, 1];

const SLICE: u8 = 1;
const KEY: u8 = 5;
const SEQUENCE: u8 = 7;
const PICTURE: u8 = 8;

/// Posição do próximo marcador, sem contar um zero que possa vir antes dele.
fn mark(bytes: &[u8]) -> Option<usize> {
    let mut at = 0;
    while let Some(third) = bytes.get(at + 2) {
        at += match third {
            1 if bytes[at] == 0 && bytes[at + 1] == 0 => return Some(at),
            0 => 1,
            _ => 3,
        };
    }
    None
}

/// Cada parte, sem o marcador nem os zeros que podem sobrar depois dela.
fn units(frame: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = mark(frame).map(|at| &frame[at + 3..]);
    std::iter::from_fn(move || {
        let unit = rest?;
        let next = mark(unit);
        rest = next.map(|at| &unit[at + 3..]);
        let unit = &unit[..next.unwrap_or(unit.len())];
        let end = unit.iter().rposition(|byte| *byte != 0);
        Some(&unit[..end.map_or(0, |last| last + 1)])
    })
}

/// Um quadro só com o que o outro lado precisa.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    /// Se ele se decodifica sozinho.
    pub key: bool,
    /// As partes, com os cabeçalhos antes de um quadro que se decodifica sozinho.
    pub bytes: Vec<u8>,
}

/// Arruma os quadros de uma sequência. Tira avisos, separadores e enchimento, e acerta o SPS.
#[derive(Default)]
pub struct Tidy {
    /// Se o SPS passa a dizer as nossas cores.
    paint: bool,
    /// O último SPS e os PPS que vieram com ele.
    headers: Vec<u8>,
    /// O que o último SPS diz.
    pub info: Option<Info>,
}

impl Tidy {
    /// Corrige os metadados do que o codificador local produziu.
    pub fn painted() -> Self {
        Self {
            paint: true,
            ..Self::default()
        }
    }

    /// Um quadro arrumado, ou `None` se não há imagem nele ou se faltam os cabeçalhos.
    pub fn frame(&mut self, frame: &[u8]) -> Option<Frame> {
        let push = |to: &mut Vec<u8>, unit: &[u8]| {
            to.extend(MARK);
            to.extend(unit);
        };
        let (mut key, mut headers) = (false, Vec::new());
        let mut info = None;
        let mut picture = false;
        let mut slices = Vec::with_capacity(frame.len());
        for unit in units(frame) {
            match unit.first().map_or(0, |first| first & 0x1F) {
                SEQUENCE => {
                    let (unit, found) = sps::tidy(unit, self.paint)?;
                    info = Some(found);
                    push(&mut headers, &unit);
                }
                PICTURE => {
                    if info.is_none() || unit.len() < 2 {
                        return None;
                    }
                    picture = true;
                    push(&mut headers, unit);
                }
                kind @ (SLICE | KEY) => {
                    key |= kind == KEY;
                    push(&mut slices, unit);
                }
                _ => {}
            }
        }
        if !headers.is_empty() {
            if !picture {
                return None;
            }
            self.info = info;
            self.headers = headers;
        }
        if slices.is_empty() || self.headers.is_empty() {
            return None;
        }
        let bytes = match key {
            // Nem todo codificador os repete.
            true => [&self.headers[..], &slices].concat(),
            false => slices,
        };
        Some(Frame { key, bytes })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 640 × 360, com cores e ordem.
    const SPS: [u8; 21] = [
        0x27, 0x64, 0x00, 0x1E, 0xAC, 0x13, 0x14, 0x24, 0x0A, 0x02, 0xFF, 0x96, 0x6A, 0x02, 0x02,
        0x02, 0x0F, 0x08, 0x04, 0x22, 0x60,
    ];
    const PPS: [u8; 2] = [0x28, 0xEE];

    fn frame(units: &[&[u8]]) -> Vec<u8> {
        let marked = units.iter().map(|unit| [&MARK[..], unit].concat());
        marked.collect::<Vec<_>>().concat()
    }

    #[test]
    fn as_partes_se_separam_com_marcador_curto_ou_longo() {
        let split = |bytes: &[u8]| units(bytes).map(<[u8]>::to_vec).collect::<Vec<_>>();
        let mixed = [0, 0, 1, 9, 8, 0, 0, 0, 1, 7, 0, 1, 0, 0, 1, 6];
        assert_eq!(split(&mixed), [vec![9, 8], vec![7, 0, 1], vec![6]]);
        // Zeros sobrando depois da última parte, e lixo antes da primeira.
        assert_eq!(split(&[5, 0, 0, 0, 1, 4, 0, 0]), [vec![4]]);
        assert_eq!(split(&[0, 0, 1]), [Vec::<u8>::new()]);
        assert!(split(&[1, 2, 3]).is_empty());
        assert!(split(&[]).is_empty());
    }

    #[test]
    fn so_passa_o_que_o_outro_lado_precisa() {
        let mut tidy = Tidy::default();
        // Separador, aviso com o nome do codificador, enchimento.
        let first = frame(&[&[9, 16], &SPS, &PPS, &[6, 5, 1], &[0x65, 1, 2], &[12, 255]]);
        let clean = tidy.frame(&first).unwrap();
        assert!(clean.key);
        assert_eq!(clean.bytes, frame(&[&SPS, &PPS, &[0x65, 1, 2]]));
        let info = tidy.info.unwrap();
        assert_eq!((info.width, info.height), (640, 360));
        // Um quadro comum em duas fatias.
        let next = tidy.frame(&frame(&[&[0x41, 5], &[0x41, 6]])).unwrap();
        assert!(!next.key);
        assert_eq!(next.bytes, frame(&[&[0x41, 5], &[0x41, 6]]));
        // Sem repetir os cabeçalhos, eles voltam antes do quadro que se decodifica sozinho.
        let again = tidy.frame(&frame(&[&[0x65, 7]])).unwrap();
        assert_eq!(again.bytes, frame(&[&SPS, &PPS, &[0x65, 7]]));
    }

    #[test]
    fn cabecalho_incompleto_nao_substitui_o_par_anterior() {
        let mut tidy = Tidy::default();
        let key = [0x65, 1];
        for part in [&SPS[..], &PPS[..]] {
            assert_eq!(tidy.frame(&frame(&[part, &key])), None);
            assert_eq!(tidy.frame(&frame(&[&key])), None);
        }
        let valid = tidy.frame(&frame(&[&SPS, &PPS, &key])).unwrap();
        assert_eq!(tidy.frame(&frame(&[&SPS, &key])), None);
        assert_eq!(tidy.frame(&frame(&[&PPS, &key])), None);
        assert_eq!(tidy.frame(&frame(&[&key])), Some(valid));
    }

    #[test]
    fn sem_imagem_ou_sem_cabecalho_nao_ha_quadro() {
        let mut tidy = Tidy::default();
        assert_eq!(tidy.frame(&frame(&[&[0x65, 1]])), None);
        assert_eq!(tidy.frame(&frame(&[&SPS, &PPS])), None);
        assert_eq!(tidy.frame(&[]), None);
        assert_eq!(tidy.frame(&[0, 0, 1]), None);
        // Os cabeçalhos podem vir em um quadro à parte.
        assert!(tidy.frame(&frame(&[&[0x65, 1]])).is_some());
        // Um SPS ilegível não apaga o que valia.
        assert_eq!(tidy.frame(&frame(&[&[0x67, 1], &[0x65, 1]])), None);
        assert!(tidy.info.is_some());
    }
}
