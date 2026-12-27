//! Quadros H.264 em Annex B: as partes deles, e a forma em que vão para a conexão.

use crate::bits::Reader;
use crate::sps;

/// Fatia de um quadro que depende de outro.
const SLICE: u8 = 1;
/// Fatia de um quadro que se decodifica sozinho.
const KEY: u8 = 5;
const SPS: u8 = 7;
const PPS: u8 = 8;
const START: [u8; 4] = [0, 0, 0, 1];

/// Onde começa o próximo código de início (`00 00 01`), a partir de `from`.
fn start(bytes: &[u8], from: usize) -> Option<usize> {
    let mut end = from + 2;
    // Só o último byte do código é 1. Um byte maior que isso exclui três começos de uma vez.
    while let Some(byte) = bytes.get(end) {
        match byte {
            0 => end += 1,
            1 if bytes[end - 2..end] == [0, 0] => return Some(end - 2),
            _ => end += 3,
        }
    }
    None
}

/// Unidades de um quadro, sem os códigos de início.
pub fn units(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut next = start(bytes, 0);
    std::iter::from_fn(move || {
        let from = next? + 3;
        next = start(bytes, from);
        let unit = &bytes[from..next.unwrap_or(bytes.len())];
        // Uma unidade nunca acaba em zero: os que sobram são do código seguinte.
        let end = unit.iter().rposition(|byte| *byte != 0);
        Some(&unit[..end.map_or(0, |last| last + 1)])
    })
}

/// O que uma unidade é.
fn kind(unit: &[u8]) -> u8 {
    unit.first().map_or(0, |head| head & 31)
}

/// O SPS de um quadro, se ele traz um.
pub fn header(frame: &[u8]) -> Option<&[u8]> {
    units(frame)
        .take_while(|unit| !matches!(kind(unit), SLICE | KEY))
        .find(|unit| kind(unit) == SPS)
}

/// Vale tentar este quadro em um decodificador novo, sem referência ao anterior.
pub fn independent(frame: &[u8]) -> bool {
    let mut sequence = false;
    let mut picture = false;
    for unit in units(frame) {
        match kind(unit) {
            SPS => {
                sequence = sps::Sps::parse(unit).is_some_and(|s| !s.is_too_large());
                picture = false;
            }
            PPS => picture = unit.len() > 1,
            KEY => return sequence && picture && unit.len() > 1,
            SLICE => return false,
            _ => {}
        }
    }
    false
}

/// O que o codificador devolveu não serve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unusable {
    /// Não há imagem, ou falta o cabeçalho dela.
    Empty,
    /// O quadro depende de um que ainda não foi enviado.
    Reordered,
}

/// Põe a saída do codificador na forma combinada: só as fatias, com SPS e PPS antes de cada quadro que se
/// decodifica sozinho. Separadores, avisos e enchimento ficam de fora.
#[derive(Default)]
pub struct Packer {
    /// SPS e PPS mais recentes, prontos para repetir.
    headers: Vec<Vec<u8>>,
}

impl Packer {
    /// Guarda SPS e PPS, que o codificador põe no primeiro quadro, em todos os que se decodificam sozinhos, ou
    /// só ao lado do vídeo.
    pub fn learn(&mut self, bytes: &[u8]) {
        for unit in units(bytes) {
            match kind(unit) {
                SPS => {
                    if let Some(declared) = sps::declare(unit) {
                        self.headers = vec![declared];
                    }
                }
                PPS if !self.headers.iter().any(|known| known == unit) => {
                    self.headers.push(unit.to_vec());
                }
                _ => {}
            }
        }
    }

    /// Se o quadro se decodifica sozinho, e os bytes para enviar.
    pub fn pack(&mut self, frame: &[u8]) -> Result<(bool, Vec<u8>), Unusable> {
        self.learn(frame);
        let slices: Vec<&[u8]> = units(frame)
            .filter(|unit| matches!(kind(unit), SLICE | KEY))
            .collect();
        let first = slices.first().ok_or(Unusable::Empty)?;
        if is_bidirectional(first) {
            return Err(Unusable::Reordered);
        }
        let key = kind(first) == KEY;
        let headers = if key { &self.headers[..] } else { &[] };
        if key
            && [SPS, PPS]
                .iter()
                .any(|want| !headers.iter().any(|unit| kind(unit) == *want))
        {
            return Err(Unusable::Empty);
        }
        let mut out = Vec::with_capacity(frame.len() + 64);
        for unit in headers.iter().map(Vec::as_slice).chain(slices) {
            out.extend(START);
            out.extend(unit);
        }
        Ok((key, out))
    }
}

/// Se a fatia usa um quadro que vem depois dela.
fn is_bidirectional(slice: &[u8]) -> bool {
    // O tipo é o segundo número, e cabe sempre nos primeiros bytes.
    let head = &slice[1..slice.len().min(12)];
    let mut read = Reader::new(head);
    let kind = read.number().and_then(|_| read.number());
    kind.is_some_and(|kind| kind % 5 == 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RAW: [u8; 27] = [
        0x67, 0x64, 0x00, 0x2a, 0xac, 0x2b, 0x40, 0x50, 0x17, 0xfc, 0xb8, 0x08, 0x80, 0x00, 0x00,
        0x03, 0x00, 0x80, 0x00, 0x00, 0x1e, 0x06, 0xd0, 0x44, 0x23, 0x50, 0x00,
    ];
    const PICTURE: [u8; 4] = [0x68, 0xee, 0x38, 0x30];
    /// Fatia de um quadro que se decodifica sozinho: primeiro bloco 0, tipo 7.
    const ALONE: [u8; 4] = [0x65, 0x88, 0x84, 0x7F];
    /// Fatia que depende do anterior: primeiro bloco 0, tipo 5.
    const NEXT: [u8; 4] = [0x41, 0x9A, 0x21, 0x7F];
    /// Fatia que depende também do seguinte: tipo 6.
    const BOTH: [u8; 4] = [0x01, 0x9E, 0x21, 0x7F];

    fn frame(units: &[&[u8]]) -> Vec<u8> {
        units.iter().fold(Vec::new(), |mut all, unit| {
            all.extend([0, 0, 1]);
            all.extend(*unit);
            all
        })
    }

    #[test]
    fn separa_as_partes_com_qualquer_codigo_de_inicio() {
        let bytes = [
            &[0, 0, 0, 0, 1, 9, 0x30][..],
            &[0, 0, 1, 0x41, 0, 0, 3, 1, 5],
            &[0, 0, 0, 1, 0x41, 7, 0, 0, 0],
        ]
        .concat();
        let found: Vec<_> = units(&bytes).collect();
        assert_eq!(found, [&[9, 0x30][..], &[0x41, 0, 0, 3, 1, 5], &[0x41, 7]]);
        for nothing in [&[][..], &[0], &[0, 0], &[1, 2, 3, 4], &[0, 0, 2, 1]] {
            assert_eq!(units(nothing).count(), 0);
        }
    }

    #[test]
    fn acha_todo_comeco_como_uma_busca_simples() {
        // Zeros, uns e outros, em todas as combinações de oito bytes.
        for number in 0..3_u32.pow(8) {
            let bytes: Vec<u8> = (0..8).map(|n| (number / 3_u32.pow(n) % 3) as u8).collect();
            let simple = bytes.windows(3).position(|w| w == [0, 0, 1]);
            assert_eq!(start(&bytes, 0), simple, "{bytes:?}");
        }
    }

    #[test]
    fn so_reabre_em_fatia_independente_com_os_dois_cabecalhos() {
        assert!(independent(&frame(&[&RAW, &PICTURE, &ALONE])));
        assert!(!independent(&frame(&[&RAW, &PICTURE, &NEXT])));
        assert!(!independent(&frame(&[&RAW, &ALONE])));
        assert!(!independent(&frame(&[&PICTURE, &ALONE])));
        assert!(!independent(&frame(&[&RAW[..3], &PICTURE, &ALONE])));
        assert!(!independent(&frame(&[&RAW, &PICTURE, &ALONE[..1]])));
        assert!(!independent(&frame(&[&RAW, &PICTURE, &NEXT, &ALONE])));
    }

    #[test]
    fn um_quadro_sozinho_leva_os_cabecalhos_e_mais_nada() {
        let mut packer = Packer::default();
        let raw = frame(&[
            &[9, 0x10],
            &RAW,
            &PICTURE,
            &[6, 5, 1, 1, 0x80],
            &ALONE,
            &ALONE,
            &[12, 0xFF, 0x80],
        ]);
        let (key, bytes) = packer.pack(&raw).unwrap();
        assert!(key);
        let kinds: Vec<u8> = units(&bytes).map(kind).collect();
        assert_eq!(kinds, [SPS, PPS, KEY, KEY]);
        assert_eq!(header(&bytes), sps::declare(&RAW).as_deref());
        assert!(bytes.starts_with(&[0, 0, 0, 1, 0x67]));
    }

    #[test]
    fn os_outros_levam_so_as_fatias() {
        let mut packer = Packer::default();
        packer.pack(&frame(&[&RAW, &PICTURE, &ALONE])).unwrap();
        let (key, bytes) = packer.pack(&frame(&[&[9, 0x30], &NEXT, &NEXT])).unwrap();
        assert!(!key);
        assert_eq!(bytes, [&START[..], &NEXT, &START, &NEXT].concat());
    }

    #[test]
    fn repete_o_cabecalho_que_o_codificador_nao_repete() {
        let mut packer = Packer::default();
        packer.pack(&frame(&[&RAW, &PICTURE, &ALONE])).unwrap();
        let (key, bytes) = packer.pack(&frame(&[&ALONE])).unwrap();
        assert!(key);
        assert_eq!(units(&bytes).map(kind).collect::<Vec<_>>(), [SPS, PPS, KEY]);
        // Também quando ele só o diz ao lado do vídeo.
        let mut packer = Packer::default();
        assert_eq!(packer.pack(&frame(&[&ALONE])), Err(Unusable::Empty));
        packer.learn(&frame(&[&RAW, &PICTURE]));
        assert!(packer.pack(&frame(&[&ALONE])).is_ok());
    }

    #[test]
    fn uma_chave_precisa_dos_dois_cabecalhos() {
        for one in [&RAW[..], &PICTURE] {
            let mut packer = Packer::default();
            assert_eq!(packer.pack(&frame(&[one, &ALONE])), Err(Unusable::Empty));
        }
    }

    #[test]
    fn um_cabecalho_novo_substitui_o_antigo() {
        let mut packer = Packer::default();
        let other = [0x68, 0xEE, 0x3C, 0x30];
        packer.pack(&frame(&[&RAW, &PICTURE, &ALONE])).unwrap();
        packer.pack(&frame(&[&RAW, &PICTURE, &ALONE])).unwrap();
        assert_eq!(packer.headers.len(), 2, "o mesmo não se acumula");
        packer.pack(&frame(&[&RAW, &other, &ALONE])).unwrap();
        assert_eq!(packer.headers[1], other);
        assert_eq!(packer.headers.len(), 2);
    }

    #[test]
    fn recusa_o_que_nao_e_uma_imagem_ou_vem_fora_de_ordem() {
        let mut packer = Packer::default();
        packer.learn(&frame(&[&RAW, &PICTURE]));
        assert_eq!(packer.pack(&[]), Err(Unusable::Empty));
        assert_eq!(packer.pack(&frame(&[&[9, 0x30]])), Err(Unusable::Empty));
        assert_eq!(packer.pack(&frame(&[&BOTH])), Err(Unusable::Reordered));
        assert!(packer.pack(&frame(&[&NEXT])).is_ok());
        assert!(
            packer.pack(&frame(&[&[0x41]])).is_ok(),
            "curta, mas não derruba"
        );
    }

    #[test]
    fn o_cabecalho_so_vale_antes_da_imagem() {
        assert_eq!(header(&frame(&[&RAW, &PICTURE, &ALONE])), Some(&RAW[..26]));
        assert_eq!(header(&frame(&[&NEXT, &RAW])), None);
        assert_eq!(header(&[]), None);
    }
}
