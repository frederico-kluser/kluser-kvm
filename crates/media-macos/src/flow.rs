//! O caminho de quem mostra: a cada vez, a imagem mais nova da tela vai para o codificador.
//!
//! Aqui se decide. Capturar, comprimir e saber onde ficam os monitores é com o sistema, por [`Stage`].

use std::time::{Duration, Instant};

use kkvm_media::{Area, Coded, End, Outlet, Quality, STILL};

use crate::place::Place;
use crate::slot::{Slot, Taken};

/// Sem nenhuma imagem neste prazo depois da escolha, a captura não funciona.
const FIRST: Duration = Duration::from_secs(5);
/// Com a tela parada, de quanto em quanto tempo conferir se alguém pediu um quadro inteiro.
const GLANCE: Duration = Duration::from_millis(50);
/// Um codificador que falha tão cedo não vai se acertar.
const SOON: Duration = Duration::from_secs(1);

/// Uma imagem da tela.
#[derive(Clone)]
pub(crate) struct Shot<I> {
    pub image: I,
    /// Em pixels.
    pub size: (u32, u32),
    /// O monitor, como estava quando a imagem saiu dele.
    pub place: Place,
    /// Quando apareceu na tela.
    pub at: Instant,
}

/// O que a captura avisa: uma imagem nova, ou que a tela se apagou.
pub(crate) type News<I> = Option<Shot<I>>;

/// Como as imagens devem sair da captura.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Form {
    pub size: (u32, u32),
    /// Quadros por segundo que se quer comprimir.
    pub rate: u32,
}

impl Form {
    pub(crate) fn new(place: Place, quality: Quality) -> Self {
        Self {
            size: place.size(quality.pixels),
            rate: quality.rate,
        }
    }
}

/// O que o sistema faz.
pub(crate) trait Stage {
    type Image;
    type Encoder: Encoder<Image = Self::Image>;

    /// Muda as próximas imagens. Repetir o que já vale não faz nada.
    fn request(&self, form: Form);

    /// A área deste monitor nas unidades do ponteiro. Se a escolha autorizada
    /// deixou de valer, interrompe antes de anunciar ou codificar o quadro.
    fn locate(&self, place: Place) -> Result<Option<Area>, End>;

    /// Abre um codificador para imagens deste tamanho.
    fn open(&self, size: (u32, u32), quality: Quality) -> Option<Self::Encoder>;
}

pub(crate) trait Encoder {
    type Image;

    /// Vale a partir do próximo quadro.
    fn tune(&mut self, quality: Quality);

    /// Se algum quadro falhou.
    fn has_failed(&self) -> bool;

    /// Comprime uma imagem de `at`. `done` recebe o quadro, talvez em outra thread. Se ele não sai, por falha
    /// ou para caber na taxa, `done` é descartada.
    fn encode(
        &self,
        image: &Self::Image,
        key: bool,
        at: Instant,
        done: impl FnOnce(Coded) + Send + 'static,
    );
}

/// Um codificador em uso.
struct Open<E> {
    encoder: E,
    size: (u32, u32),
    since: Instant,
}

/// Mostra a tela até alguém encerrar. Só devolve erro se não consegue continuar.
pub(crate) fn run<S: Stage>(
    stage: &S,
    outlet: &Outlet,
    slot: &Slot<News<S::Image>>,
) -> Result<(), End> {
    let limit = Instant::now() + FIRST;
    // Só uma imagem diz de que monitor ela é.
    let first = loop {
        match slot.take(limit.saturating_duration_since(Instant::now())) {
            Taken::New(Some(shot)) => break shot,
            Taken::New(None) => {}
            Taken::Nothing => return Err(End::Failed),
            Taken::Over => return Ok(()),
        }
    };
    let mut area = stage.locate(first.place)?;
    let mut shot = Some(first);
    outlet.chosen(area);
    let mut open: Option<Open<S::Encoder>> = None;
    let mut sent = None;
    while let Some(turn) = outlet.turn() {
        let still = sent.map_or(Duration::ZERO, |at: Instant| {
            STILL.saturating_sub(at.elapsed())
        });
        let patience = match shot {
            Some(_) if turn.key => Duration::ZERO,
            Some(_) => still.min(GLANCE),
            None => GLANCE,
        };
        let fresh = match slot.take(patience) {
            Taken::New(news) => {
                shot = news;
                true
            }
            Taken::Nothing => false,
            Taken::Over => return Ok(()),
        };
        let Some(now) = &shot else { continue };
        let place = stage.locate(now.place)?;
        if area != place {
            // Quem assiste precisa saber do lugar antes de ver a imagem. O quadro desta vez não serviria.
            drop(turn);
            area = place;
            outlet.chosen(area);
            continue;
        }
        let quality = turn.quality;
        let form = Form::new(now.place, quality);
        stage.request(form);
        if now.size != form.size {
            // De antes do pedido: a proporção pode ser outra.
            shot = None;
            continue;
        }
        if !fresh && !turn.key && !still.is_zero() {
            continue;
        }
        let usable = |open: &Open<S::Encoder>| open.size == now.size && !open.encoder.has_failed();
        let new = !open.as_ref().is_some_and(usable);
        if new {
            let old = open.take();
            if old.is_some_and(|old| old.encoder.has_failed() && old.since.elapsed() < SOON) {
                return Err(End::Failed);
            }
            open = stage.open(now.size, quality).map(|encoder| Open {
                encoder,
                size: now.size,
                since: Instant::now(),
            });
        }
        let Open { encoder, .. } = open.as_mut().ok_or(End::Failed)?;
        encoder.tune(quality);
        let at = if fresh { now.at } else { Instant::now() };
        let key = turn.key || new;
        encoder.encode(&now.image, key, at, move |frame| turn.give(frame));
        sent = Some(Instant::now());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
