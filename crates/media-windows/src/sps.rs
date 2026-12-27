//! O cabeçalho de um vídeo H.264 que diz o tamanho e as cores (SPS).

use kkvm_media::{Colors, Matrix};

use crate::bits::{Reader, Writer};

/// Blocos de 16 × 16 em um quadro do nível 4.2, o maior que o protocolo usa. Um quadro que peça mais do que
/// isto nem chega ao decodificador: quem o manda poderia ocupar a memória que quisesse.
pub const LARGEST: u32 = 8_704;

/// O que interessa de um SPS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sps {
    pub profile: u8,
    /// Dez vezes o nível: 42 é o 4.2.
    pub level: u8,
    /// Tamanho à vista, já sem as sobras.
    pub width: u32,
    pub height: u32,
    /// Blocos de 16 × 16 em um quadro, com as sobras.
    pub blocks: u32,
    /// Matriz e faixa, se o vídeo as diz.
    matrix: Option<Matrix>,
    full: Option<bool>,
    /// Quantos quadros podem sair fora de ordem, se o vídeo diz.
    pub reorder: Option<u32>,
    /// Quadros guardados como referência.
    references: u32,
    /// Bits antes da parte opcional, onde ficam as cores.
    optional: usize,
}

impl Sps {
    /// Lê uma unidade inteira, com o byte de tipo. `None` se ela não faz sentido.
    pub fn parse(unit: &[u8]) -> Option<Self> {
        let bytes = unescape(unit.get(1..)?);
        let read = &mut Reader::new(&bytes);
        let profile = read.bits(8)? as u8;
        read.bits(8)?;
        let level = read.bits(8)? as u8;
        read.number()?;
        let mut chroma = 1;
        if matches!(profile, 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128) {
            chroma = read.number()?;
            if chroma == 3 {
                read.flag()?;
            }
            read.number()?;
            read.number()?;
            read.flag()?;
            if read.flag()? {
                scaling(read, chroma)?;
            }
        }
        read.number()?;
        match read.number()? {
            0 => {
                read.number()?;
            }
            1 => {
                read.flag()?;
                read.signed()?;
                read.signed()?;
                for _ in 0..read.number()?.min(255) {
                    read.signed()?;
                }
            }
            _ => {}
        }
        let references = read.number()?;
        read.flag()?;
        let columns = read.number()?.checked_add(1)?;
        let rows = read.number()?.checked_add(1)?;
        // Quadros entrelaçados contam as linhas em pares.
        let progressive = read.flag()?;
        let rows = rows.checked_mul(if progressive { 1 } else { 2 })?;
        if !progressive {
            read.flag()?;
        }
        read.flag()?;
        let (mut width, mut height) = (columns.checked_mul(16)?, rows.checked_mul(16)?);
        if read.flag()? {
            let across = if matches!(chroma, 1 | 2) { 2 } else { 1 };
            let down = if chroma == 1 { 2 } else { 1 } * if progressive { 1 } else { 2 };
            let mut side = |unit: u32| {
                let both = read.number()?.checked_add(read.number()?)?;
                both.checked_mul(unit)
            };
            width = width.checked_sub(side(across)?)?;
            height = height.checked_sub(side(down)?)?;
        }
        let mut sps = Self {
            profile,
            level,
            width,
            height,
            blocks: columns.checked_mul(rows)?,
            matrix: None,
            full: None,
            reorder: None,
            references,
            optional: read.position(),
        };
        if read.flag()? {
            sps.options(read)?;
        }
        (width > 0 && height > 0).then_some(sps)
    }

    /// A parte opcional (VUI).
    fn options(&mut self, read: &mut Reader<'_>) -> Option<()> {
        if read.flag()? && read.bits(8)? == 255 {
            read.bits(32)?;
        }
        if read.flag()? {
            read.flag()?;
        }
        if read.flag()? {
            read.bits(3)?;
            self.full = Some(read.flag()?);
            if read.flag()? {
                read.bits(16)?;
                self.matrix = match read.bits(8)? {
                    1 => Some(Matrix::Bt709),
                    5 | 6 => Some(Matrix::Bt601),
                    _ => None,
                };
            }
        }
        if read.flag()? {
            read.number()?;
            read.number()?;
        }
        if read.flag()? {
            read.bits(32)?;
            read.bits(32)?;
            read.flag()?;
        }
        let mut clocks = 0;
        for _ in 0..2 {
            if read.flag()? {
                clock(read)?;
                clocks += 1;
            }
        }
        if clocks > 0 {
            read.flag()?;
        }
        read.flag()?;
        if read.flag()? {
            read.flag()?;
            for _ in 0..4 {
                read.number()?;
            }
            self.reorder = Some(read.number()?);
        }
        Some(())
    }

    /// Como passar os planos para RGB. Sem a matriz, vale o costume: a de alta definição a partir de 720
    /// linhas.
    pub fn colors(&self) -> Colors {
        let custom = match self.height {
            0..720 => Matrix::Bt601,
            _ => Matrix::Bt709,
        };
        Colors {
            matrix: self.matrix.unwrap_or(custom),
            full: self.full.unwrap_or(false),
        }
    }

    /// Se é maior do que o protocolo deixa.
    pub fn is_too_large(&self) -> bool {
        self.blocks > LARGEST
    }
}

/// O mesmo SPS, dizendo o que o codificador do Windows cala: cores BT.709 de 16 a 235, e nenhum quadro fora de
/// ordem. Sem isso alguns decodificadores escolhem outra matriz ou seguram quadros.
///
/// O resto da parte opcional sai: relógio e memória do decodificador só valem com avisos (SEI) que não são
/// enviados.
pub fn declare(unit: &[u8]) -> Option<Vec<u8>> {
    let sps = Sps::parse(unit)?;
    let bytes = unescape(&unit[1..]);
    let (mut read, mut out) = (Reader::new(&bytes), Writer::default());
    for _ in 0..sps.optional {
        out.flag(read.flag()?);
    }
    out.flag(true);
    // Pixels quadrados.
    out.flag(true);
    out.bits(1, 8);
    out.flag(false);
    // Vídeo sem padrão de TV, de 16 a 235, e BT.709 nos três campos: primárias, curva e matriz.
    out.flag(true);
    out.bits(5, 3);
    out.flag(false);
    out.flag(true);
    (0..3).for_each(|_| out.bits(1, 8));
    // Posição da cor, relógio, memória do decodificador (duas) e estrutura do quadro.
    (0..5).for_each(|_| out.flag(false));
    out.flag(true);
    out.flag(true);
    // Sem limite de bytes por quadro ou por bloco; movimento de até 2^16 quartos de pixel.
    [0, 0, 16, 16].into_iter().for_each(|n| out.number(n));
    out.number(0);
    out.number(sps.references.max(1));
    let mut declared = vec![unit[0]];
    escape(&out.finish(), &mut declared);
    Some(declared)
}

fn scaling(read: &mut Reader<'_>, chroma: u32) -> Option<()> {
    let lists = if chroma == 3 { 12 } else { 8 };
    for list in 0..lists {
        if !read.flag()? {
            continue;
        }
        let (mut last, mut next) = (8, 8);
        for _ in 0..if list < 6 { 16 } else { 64 } {
            if next != 0 {
                next = (last + read.signed()?).rem_euclid(256);
            }
            if next != 0 {
                last = next;
            }
        }
    }
    Some(())
}

/// Como o decodificador deve controlar a memória dele. Só importa para chegar ao que vem depois.
fn clock(read: &mut Reader<'_>) -> Option<()> {
    let count = read.number()?.min(31);
    read.bits(8)?;
    for _ in 0..=count {
        read.number()?;
        read.number()?;
        read.flag()?;
    }
    read.bits(20)?;
    Some(())
}

/// Tira o byte que impede um código de início no meio dos dados.
fn unescape(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut zeros = 0;
    for &byte in bytes {
        if zeros >= 2 && byte == 3 {
            zeros = 0;
            continue;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        out.push(byte);
    }
    out
}

fn escape(bytes: &[u8], out: &mut Vec<u8>) {
    let mut zeros = 0;
    for &byte in bytes {
        if zeros >= 2 && byte <= 3 {
            out.push(3);
            zeros = 0;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        out.push(byte);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// O que o codificador da Microsoft escreveu no Windows Server 2025, para 360, 720 e 1080 linhas.
    const MICROSOFT: [(&str, (u32, u32)); 3] = [
        (
            "6764002aac2b405017fcb80880000003008000001e06d044235000",
            (640, 360),
        ),
        (
            "6764002aac2b402802dd8088000003000800000301e06d04423500",
            (1280, 720),
        ),
        (
            "6764002aac2b403c0113f2e022000003000200000300f01b41108d4000",
            (1920, 1080),
        ),
    ];

    fn hex(text: &str) -> Vec<u8> {
        let digits = |n: usize| u8::from_str_radix(&text[n..n + 2], 16).unwrap();
        (0..text.len()).step_by(2).map(digits).collect()
    }

    #[test]
    fn le_o_que_o_codificador_do_windows_escreve() {
        for (text, size) in MICROSOFT {
            let sps = Sps::parse(&hex(text)).unwrap();
            assert_eq!((sps.width, sps.height), size, "sem as sobras");
            assert_eq!((sps.profile, sps.level), (100, 42));
            assert_eq!(sps.reorder, Some(0));
            assert_eq!((sps.matrix, sps.full), (None, None), "ele não diz as cores");
            assert!(!sps.is_too_large());
        }
    }

    #[test]
    fn a_versao_enviada_diz_as_cores_e_a_ordem() {
        for (text, size) in MICROSOFT {
            let unit = hex(text);
            let declared = declare(&unit).unwrap();
            let (before, after) = (Sps::parse(&unit).unwrap(), Sps::parse(&declared).unwrap());
            assert_eq!((after.width, after.height), size);
            assert_eq!((after.profile, after.level), (100, 42));
            assert_eq!(
                after.colors(),
                Colors {
                    matrix: Matrix::Bt709,
                    full: false
                }
            );
            assert_eq!(
                (after.matrix, after.full),
                (Some(Matrix::Bt709), Some(false))
            );
            assert_eq!(after.reorder, Some(0));
            // Tudo o que vem antes da parte opcional fica igual.
            assert_eq!(after.optional, before.optional);
            let whole = before.optional / 8;
            assert_eq!(
                unescape(&declared[1..])[..whole],
                unescape(&unit[1..])[..whole]
            );
            assert_eq!(
                declare(&declared).unwrap(),
                declared,
                "dizer de novo não muda nada"
            );
        }
    }

    /// Um SPS mínimo, de `columns` × `rows` blocos, com ou sem parte opcional.
    fn built(columns: u32, rows: u32, options: impl FnOnce(&mut Writer)) -> Vec<u8> {
        let mut out = Writer::default();
        out.bits(77, 8);
        out.bits(0, 8);
        out.bits(42, 8);
        // Número, contagem de quadros, ordem de saída, referências e saltos.
        [0, 0, 2, 1].into_iter().for_each(|n| out.number(n));
        out.flag(false);
        out.number(columns - 1);
        out.number(rows - 1);
        out.flag(true);
        out.flag(true);
        out.flag(false);
        options(&mut out);
        let mut unit = vec![0x67];
        escape(&out.finish(), &mut unit);
        unit
    }

    #[test]
    fn sem_cores_vale_o_costume() {
        let small = Sps::parse(&built(40, 44, |out| out.flag(false))).unwrap();
        assert_eq!(small.height, 704);
        assert_eq!(
            small.colors(),
            Colors {
                matrix: Matrix::Bt601,
                full: false
            }
        );
        let large = Sps::parse(&built(80, 45, |out| out.flag(false))).unwrap();
        assert_eq!(large.height, 720);
        assert_eq!(
            large.colors(),
            Colors {
                matrix: Matrix::Bt709,
                full: false
            }
        );
        assert_eq!(large.reorder, None);
    }

    #[test]
    fn cores_ditas_valem_mais_que_o_costume() {
        let saying = |full: bool, matrix: u32| {
            built(80, 45, move |out| {
                out.flag(true);
                out.flag(false);
                out.flag(false);
                out.flag(true);
                out.bits(5, 3);
                out.flag(full);
                out.flag(true);
                out.bits(0x0101, 16);
                out.bits(matrix, 8);
                (0..6).for_each(|_| out.flag(false));
            })
        };
        let colors = |full, matrix| Sps::parse(&saying(full, matrix)).unwrap().colors();
        assert_eq!(
            colors(true, 6),
            Colors {
                matrix: Matrix::Bt601,
                full: true
            }
        );
        assert_eq!(colors(false, 5).matrix, Matrix::Bt601);
        assert_eq!(
            colors(true, 1),
            Colors {
                matrix: Matrix::Bt709,
                full: true
            }
        );
        // “Não sei” não troca o costume.
        assert_eq!(colors(false, 2).matrix, Matrix::Bt709);
    }

    #[test]
    fn um_quadro_maior_que_o_nivel_4_2_e_grande_demais() {
        let size = |columns, rows| Sps::parse(&built(columns, rows, |out| out.flag(false)));
        assert!(!size(120, 68).unwrap().is_too_large());
        assert!(!size(128, 68).unwrap().is_too_large());
        assert!(size(129, 68).unwrap().is_too_large());
        assert!(size(4_096, 4_096).unwrap().is_too_large());
        // Contas que não cabem não viram um tamanho pequeno.
        assert_eq!(size(1 << 31, 1 << 31), None);
    }

    #[test]
    fn um_cabecalho_cortado_ou_sorteado_nao_derruba_nada() {
        for (text, _) in MICROSOFT {
            let unit = hex(text);
            for end in 0..10 {
                assert_eq!(Sps::parse(&unit[..end]), None, "{end} bytes");
                assert_eq!(declare(&unit[..end]), None);
            }
            for place in 1..unit.len() {
                for bit in 0..8 {
                    let mut other = unit.clone();
                    other[place] ^= 1 << bit;
                    let _ = (Sps::parse(&other), declare(&other));
                }
            }
        }
    }

    #[test]
    fn o_byte_de_protecao_vai_e_volta() {
        let bytes = [0, 0, 0, 0, 0, 1, 0, 0, 3, 7, 0, 0];
        let mut safe = Vec::new();
        escape(&bytes, &mut safe);
        assert!(!safe.windows(3).any(|w| w[0] == 0 && w[1] == 0 && w[2] < 3));
        assert_eq!(unescape(&safe), bytes);
    }
}
