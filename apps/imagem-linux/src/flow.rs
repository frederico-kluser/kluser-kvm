//! O que fazer a cada momento enquanto a tela é mostrada.
//!
//! Aqui só se decide. Quem captura, comprime e fala com a janela conta o que houve e pergunta o próximo passo.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use kkvm_media::{Area, End, Quality, STILL};

use crate::place::{self, Output};

/// Sem nenhuma imagem neste prazo depois da escolha, a captura não funciona.
const FIRST: Duration = Duration::from_secs(8);
/// Quanto esperar pela primeira imagem de um monitor que mudou de tamanho.
const RESIZED: Duration = Duration::from_secs(2);
/// O portal, o compositor e o PipeWire avisam do fim em qualquer ordem. Só os três juntos dizem o motivo.
const GRACE: Duration = Duration::from_millis(300);

/// Uma imagem da tela.
#[derive(Clone, Debug)]
pub struct Shot<I> {
    pub image: I,
    /// Em pixels, com o monitor já de pé.
    pub size: (u32, u32),
    /// Quando ela apareceu na tela.
    pub at: Instant,
    /// Quando ela chegou aqui.
    pub came: Instant,
}

/// Uma vez de comprimir.
#[derive(Clone, Copy, Debug)]
pub struct Ask {
    pub key: bool,
    pub quality: Quality,
}

/// Um aviso de que a captura acabou.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sign {
    /// O portal encerrou a sessão.
    Closed,
    /// O que era capturado saiu do PipeWire.
    Removed,
    /// A captura falhou.
    Broken,
}

/// O próximo passo.
#[derive(Debug, PartialEq)]
pub enum Step<I> {
    /// Esperar uma novidade ou este instante.
    Wait(Option<Instant>),
    /// Devolver tantas vezes sem quadro e contar onde o monitor está.
    Tell { unused: usize, area: Option<Area> },
    /// Comprimir uma imagem para a vez mais antiga.
    Encode {
        image: I,
        /// Ela ainda não foi comprimida.
        new: bool,
        key: bool,
        quality: Quality,
        at: Instant,
    },
    /// Dizer por que acabou, e terminar.
    End(End),
}

pub struct Flow<I> {
    asks: VecDeque<Ask>,
    /// A imagem mais nova, e se ela ainda não foi comprimida.
    shot: Option<Shot<I>>,
    fresh: bool,
    /// Quando o último quadro foi comprimido.
    sent: Option<Instant>,
    outputs: Vec<Output>,
    /// Quando a pessoa escolheu.
    chosen: Option<Instant>,
    /// O monitor escolhido, se dá para saber qual é.
    monitor: Option<Monitor>,
    /// O último lugar contado.
    told: Option<Option<Area>>,
    signs: Vec<Sign>,
    /// Quando chegou o primeiro aviso.
    warned: Option<Instant>,
    over: Option<End>,
}

struct Monitor {
    id: u32,
    area: Area,
    /// Desde quando ele tem este tamanho.
    since: Instant,
}

impl<I> Default for Flow<I> {
    fn default() -> Self {
        Self {
            asks: VecDeque::new(),
            shot: None,
            fresh: false,
            sent: None,
            outputs: Vec::new(),
            chosen: None,
            monitor: None,
            told: None,
            signs: Vec::new(),
            warned: None,
            over: None,
        }
    }
}

impl<I: Clone> Flow<I> {
    /// A janela deu uma vez.
    pub fn ask(&mut self, ask: Ask) {
        // O Outlet só empresta duas vezes. Um pedido além delas quebra o protocolo.
        if self.asks.len() >= 2 {
            self.end(End::Failed);
        } else {
            self.asks.push_back(ask);
        }
    }

    /// Chegou uma imagem. Devolve a que ela substitui.
    pub fn show(&mut self, shot: Shot<I>) -> Option<Shot<I>> {
        self.fresh = true;
        self.shot.replace(shot)
    }

    /// Os monitores ligados mudaram, ou são conhecidos agora.
    pub fn arrange(&mut self, outputs: Vec<Output>, now: Instant) {
        self.outputs = outputs;
        let Some(monitor) = &mut self.monitor else {
            return;
        };
        let found = self.outputs.iter().find(|output| output.id == monitor.id);
        let Some(Output { area, .. }) = found else {
            self.over.get_or_insert(End::SourceGone);
            return;
        };
        if (area.width, area.height) != (monitor.area.width, monitor.area.height) {
            monitor.since = now;
        }
        monitor.area = *area;
    }

    /// A pessoa escolheu o que está neste lugar, segundo o portal.
    pub fn choose(&mut self, area: Option<Area>, now: Instant) {
        self.chosen = Some(now);
        let id = area.and_then(|area| place::find(&self.outputs, area));
        let output = self.outputs.iter().find(|output| Some(output.id) == id);
        self.monitor = output.map(|output| Monitor {
            id: output.id,
            area: output.area,
            since: now,
        });
    }

    /// Algo avisou que a captura acabou.
    pub fn warn(&mut self, sign: Sign, now: Instant) {
        self.warned.get_or_insert(now);
        if !self.signs.contains(&sign) {
            self.signs.push(sign);
        }
    }

    /// Acabou, e o motivo é certo. Só o primeiro vale.
    pub fn end(&mut self, why: End) {
        self.over.get_or_insert(why);
    }

    /// A autorização pode acabar enquanto o codificador está trabalhando.
    pub fn stopped(&self) -> bool {
        self.over.is_some() || self.warned.is_some()
    }

    /// O que fazer agora.
    pub fn next(&mut self, now: Instant) -> Step<I> {
        if let Some(step) = self.ending(now) {
            return step;
        }
        let Some(shot) = &self.shot else {
            let limit = self.chosen.map(|at| at + FIRST);
            return match limit {
                Some(limit) if now >= limit => Step::End(End::Failed),
                _ => Step::Wait(limit),
            };
        };
        let area = match self.locate(shot, now) {
            Ok(area) => area,
            Err(limit) => return Step::Wait(Some(limit)),
        };
        if self.told != Some(area) {
            // As vezes na mão são do lugar antigo. A conexão dá outras quando souber do novo.
            self.told = Some(area);
            let unused = self.asks.drain(..).count();
            return Step::Tell { unused, area };
        }
        let Some(ask) = self.asks.front() else {
            return Step::Wait(None);
        };
        let quality = crate::pace::readable(ask.quality, shot.size);
        // O Outlet já regula a cadência pedida pela rede. Espere aqui só pelo
        // intervalo adicional da compressão ou pela repetição de uma tela parada.
        let interval = if !self.fresh {
            STILL
        } else if quality.rate < ask.quality.rate {
            quality.interval()
        } else {
            Duration::ZERO
        };
        if !ask.key
            && let Some(due) = self.sent.map(|at| at + interval)
            && now < due
        {
            return Step::Wait(Some(due));
        }
        let step = Step::Encode {
            image: shot.image.clone(),
            new: self.fresh,
            key: ask.key,
            quality,
            at: if self.fresh { shot.at } else { now },
        };
        self.asks.pop_front();
        (self.fresh, self.sent) = (false, Some(now));
        step
    }

    /// O fim, ou a espera pelos outros avisos dele. Nada mais é comprimido depois do primeiro.
    fn ending(&self, now: Instant) -> Option<Step<I>> {
        if let Some(why) = self.over {
            return Some(Step::End(why));
        }
        let limit = self.warned? + GRACE;
        if now < limit {
            return Some(Step::Wait(Some(limit)));
        }
        // Um monitor desligado já teria encerrado, em `arrange`. Então quem fechou a sessão foi a pessoa.
        let why = [
            (Sign::Closed, End::Cancelled),
            (Sign::Removed, End::SourceGone),
        ];
        let why = why.into_iter().find(|(sign, _)| self.signs.contains(sign));
        Some(Step::End(why.map_or(End::Failed, |(_, end)| end)))
    }

    /// Onde está o monitor desta imagem, ou até quando esperar por uma dele como ele é agora.
    fn locate(&self, shot: &Shot<I>, now: Instant) -> Result<Option<Area>, Instant> {
        let Some(monitor) = &self.monitor else {
            return Ok(None);
        };
        if shot.came >= monitor.since && place::fits(shot.size, monitor.area) {
            return Ok(Some(monitor.area));
        }
        // Passado o prazo, a imagem segue sem lugar, e o ponteiro fica relativo.
        let limit = monitor.since + RESIZED;
        if now < limit { Err(limit) } else { Ok(None) }
    }
}

#[cfg(test)]
mod tests;
