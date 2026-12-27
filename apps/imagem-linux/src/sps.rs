//! O cabeçalho de uma sequência H.264, o SPS.
//!
//! Dois dados dele importam aqui, e nem todo codificador os escreve: as cores da imagem, e que os quadros saem
//! na mesma ordem em que entram. Sem o segundo, alguns decodificadores seguram cada imagem à espera de uma
//! que devesse aparecer antes. Por isso o cabeçalho é copiado campo a campo, com esses dois acertados.

use kkvm_media::{Colors, Matrix};

use crate::bits::{Reader, Writer};

/// O que interessa a quem decodifica.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    /// O número do perfil. 100 é o High.
    pub profile: u8,
    /// O nível vezes dez.
    pub level: u8,
    /// Em pixels, já sem as sobras.
    pub width: u32,
    /// Em pixels, já sem as sobras.
    pub height: u32,
    /// Como as cores foram feitas, ou o costume para este tamanho.
    pub colors: Colors,
    /// Quantos quadros podem sair fora de ordem, se o original dizia.
    pub reordered: Option<u32>,
}

/// Copia o cabeçalho para um que garante a ordem. Com `paint`, ele também diz que as cores são BT.709 de 16 a
/// 235. O `unit` vem sem o marcador. `None` se não é um SPS que se entenda.
pub fn tidy(unit: &[u8], paint: bool) -> Option<(Vec<u8>, Info)> {
    let (header, body) = unit.split_first()?;
    let body = unescape(body);
    let mut copy = Copy {
        from: Reader::new(&body),
        to: Writer::default(),
    };
    let info = sequence(&mut copy, paint)?;
    let mut out = vec![*header];
    escape(&copy.to.finish(), &mut out);
    Some((out, info))
}

/// Lê um campo e o escreve igual.
struct Copy<'a> {
    from: Reader<'a>,
    to: Writer,
}

impl Copy<'_> {
    fn fixed(&mut self, bits: u32) -> Option<u32> {
        let value = self.from.fixed(bits)?;
        self.to.fixed(value, bits);
        Some(value)
    }

    fn flag(&mut self) -> Option<bool> {
        self.fixed(1).map(|bit| bit == 1)
    }

    fn variable(&mut self) -> Option<u32> {
        let value = self.from.variable()?;
        self.to.variable(value);
        Some(value)
    }

    fn variables(&mut self, count: u32) -> Option<()> {
        (0..count).try_for_each(|_| self.variable().map(drop))
    }

    /// Escreve um campo de um bit que não existia ou que muda.
    fn put(&mut self, flag: bool) {
        self.to.fixed(flag.into(), 1);
    }
}

fn sequence(copy: &mut Copy<'_>, paint: bool) -> Option<Info> {
    let profile = copy.fixed(8)? as u8;
    copy.fixed(8)?;
    let level = copy.fixed(8)? as u8;
    copy.variable()?;
    let mut chroma = 1;
    if matches!(
        profile,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        chroma = copy.variable()?;
        if chroma == 3 {
            copy.flag()?;
        }
        copy.variables(2)?;
        copy.flag()?;
        if copy.flag()? {
            for list in 0..if chroma == 3 { 12 } else { 8 } {
                if copy.flag()? {
                    scaling(copy, if list < 6 { 16 } else { 64 })?;
                }
            }
        }
    }
    copy.variable()?;
    match copy.variable()? {
        0 => copy.variables(1)?,
        1 => {
            copy.flag()?;
            copy.variables(2)?;
            let cycle = copy.variable()?;
            copy.variables(cycle)?;
        }
        _ => {}
    }
    let references = copy.variable()?;
    copy.flag()?;
    let blocks = [copy.variable()?, copy.variable()?].map(|side| side.saturating_add(1));
    let whole = copy.flag()?;
    if !whole {
        copy.flag()?;
    }
    copy.flag()?;
    let mut crop = [0; 4];
    if copy.flag()? {
        for side in &mut crop {
            *side = copy.variable()?;
        }
    }
    // Uma linha de blocos vale duas quando o vídeo é entrelaçado, e as sobras contam pixels de cor.
    let fields = if whole { 1 } else { 2 };
    let unit = match chroma {
        0 | 3 => (1, fields),
        1 => (2, 2 * fields),
        _ => (2, fields),
    };
    let side = |blocks: u32, rows: u32, unit: u32, crop: [u32; 2]| {
        let cut = crop[0].checked_add(crop[1])?.checked_mul(unit)?;
        let side = blocks.checked_mul(16 * rows)?.checked_sub(cut)?;
        (side > 0).then_some(side)
    };
    let width = side(blocks[0], 1, unit.0, [crop[0], crop[1]])?;
    let height = side(blocks[1], fields, unit.1, [crop[2], crop[3]])?;
    let (told, reordered) = usability(copy, paint, references)?;
    let matrix = match told.map(|(matrix, _)| matrix) {
        Some(1) => Matrix::Bt709,
        Some(4..=6) => Matrix::Bt601,
        // Sem dizer, vale o costume.
        _ if height < 720 => Matrix::Bt601,
        _ => Matrix::Bt709,
    };
    Some(Info {
        profile,
        level,
        width,
        height,
        colors: Colors {
            matrix,
            full: told.is_some_and(|(_, full)| full),
        },
        reordered,
    })
}

fn scaling(copy: &mut Copy<'_>, size: u32) -> Option<()> {
    let (mut last, mut next) = (8, 8);
    for _ in 0..size {
        if next != 0 {
            let code = copy.variable()?;
            // Um código ímpar é positivo, e um par, negativo.
            let half = (i64::from(code) + 1) / 2;
            let delta = if code % 2 == 1 { half } else { -half };
            next = (last + delta + 256).rem_euclid(256);
        }
        if next != 0 {
            last = next;
        }
    }
    Some(())
}

/// O código da matriz e se a faixa é completa.
type MatrixRange = (u8, bool);

/// A parte opcional do fim. Devolve a matriz e a faixa das cores que ela passou a dizer, e a reordenação que
/// dizia antes.
fn usability(
    copy: &mut Copy<'_>,
    paint: bool,
    references: u32,
) -> Option<(Option<MatrixRange>, Option<u32>)> {
    let present = copy.from.fixed(1)? == 1;
    copy.put(true);
    let mut told = None;
    if present {
        if copy.flag()? && copy.fixed(8)? == 255 {
            copy.fixed(32)?;
        }
        if copy.flag()? {
            copy.flag()?;
        }
        // As cores saem daqui para voltar ao mesmo lugar, talvez outras.
        let mut found = None;
        if copy.from.fixed(1)? == 1 {
            let (kind, full) = (copy.from.fixed(3)?, copy.from.fixed(1)?);
            let described = copy.from.fixed(1)? == 1;
            let parts = match described {
                true => Some([
                    copy.from.fixed(8)?,
                    copy.from.fixed(8)?,
                    copy.from.fixed(8)?,
                ]),
                false => None,
            };
            found = Some((kind, full, parts));
        }
        if let Some((_, full, parts)) = found {
            // O 2 diz que ninguém sabe.
            told = Some((parts.map_or(2, |parts| parts[2] as u8), full == 1));
        }
        match found {
            Some((kind, full, parts)) if !paint => {
                copy.put(true);
                copy.to.fixed(kind, 3);
                copy.to.fixed(full, 1);
                copy.put(parts.is_some());
                for part in parts.into_iter().flatten() {
                    copy.to.fixed(part, 8);
                }
            }
            _ => told = colors(copy, paint).or(told),
        }
        if copy.flag()? {
            copy.variables(2)?;
        }
        if copy.flag()? {
            copy.fixed(32)?;
            copy.fixed(32)?;
            copy.flag()?;
        }
        let buffers = [buffer(&mut copy.from)?, buffer(&mut copy.from)?];
        if buffers.contains(&true) {
            copy.from.fixed(1)?;
        }
        copy.from.fixed(1)?;
    } else {
        copy.put(false);
        copy.put(false);
        told = colors(copy, paint);
        copy.put(false);
        copy.put(false);
    }
    // O modelo de buffer e a estrutura dos quadros só servem com mensagens que não mandamos.
    for _ in 0..3 {
        copy.put(false);
    }
    let restricted = present && copy.from.fixed(1)? == 1;
    copy.put(true);
    let mut reordered = None;
    if restricted {
        copy.flag()?;
        copy.variables(4)?;
        reordered = Some(copy.from.variable()?);
    } else {
        // O que vale quando ninguém diz: vetores que saem da imagem, e nenhum outro limite.
        copy.put(true);
        for limit in [2, 1, 15, 15] {
            copy.to.variable(limit);
        }
    }
    copy.to.variable(0);
    copy.to.variable(references.max(1));
    Some((told, reordered))
}

/// Escreve as nossas cores, ou que ninguém as diz.
fn colors(copy: &mut Copy<'_>, paint: bool) -> Option<MatrixRange> {
    copy.put(paint);
    if !paint {
        return None;
    }
    // Vídeo de tipo não dito, de 16 a 235, com cores descritas: primárias, curva e matriz do BT.709.
    copy.to.fixed(5, 3);
    copy.put(false);
    copy.put(true);
    for _ in 0..3 {
        copy.to.fixed(1, 8);
    }
    Some((1, false))
}

/// Pula um modelo de buffer. Devolve se havia um.
fn buffer(from: &mut Reader<'_>) -> Option<bool> {
    if from.fixed(1)? == 0 {
        return Some(false);
    }
    let count = from.variable()?;
    from.fixed(8)?;
    for _ in 0..=count {
        from.variable()?;
        from.variable()?;
        from.fixed(1)?;
    }
    from.fixed(20)?;
    Some(true)
}

/// Tira o 3 que separa dois zeros do que pareceria um marcador.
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
mod tests;
