//! Elementos do GStreamer em fila, alimentados e esvaziados por quem chama.
//!
//! Sem uma origem nem filas próprias, cada elemento trabalha na thread de quem empurra, e o quadro sai na mesma
//! chamada em que entra. Quem usa outra thread, como o NVENC, é esperado em [`Line::pull`].

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use gst::prelude::*;

pub(super) struct Line {
    /// Os elementos de uma mesma cena dividem a placa de vídeo.
    scene: gst::Pipeline,
    elements: Vec<gst::Element>,
    feed: gst::Pad,
    drain: gst::Pad,
    out: Arc<Out>,
}

/// O que já saiu da fila.
#[derive(Default)]
struct Out {
    ready: Mutex<VecDeque<gst::Buffer>>,
    news: Condvar,
}

impl Out {
    fn lock(&self) -> MutexGuard<'_, VecDeque<gst::Buffer>> {
        self.ready.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Line {
    /// Liga os elementos, que recebem `caps`.
    pub(super) fn new(
        scene: &gst::Pipeline,
        elements: Vec<gst::Element>,
        caps: &gst::Caps,
    ) -> Option<Self> {
        let out = Arc::<Out>::default();
        let feed = gst::Pad::builder(gst::PadDirection::Src)
            .name("entrada")
            .query_function(|pad, parent, query| {
                if let gst::QueryViewMut::Latency(latency) = query.view_mut() {
                    // Só para uma origem ao vivo os codificadores de placa soltam cada quadro na hora.
                    latency.set(true, gst::ClockTime::ZERO, None);
                    return true;
                }
                gst::Pad::query_default(pad, parent, query)
            })
            .build();
        let ready = out.clone();
        let drain = gst::Pad::builder(gst::PadDirection::Sink)
            .name("saida")
            .chain_function(move |_, _, buffer| {
                ready.lock().push_back(buffer);
                ready.news.notify_one();
                Ok(gst::FlowSuccess::Ok)
            })
            // Nenhum aviso interessa, e recusar um encerraria a fila.
            .event_function(|_, _, _| true)
            .query_function(|pad, parent, query| {
                if let gst::QueryViewMut::Allocation(allocation) = query.view_mut() {
                    // Aceita linhas com sobra no fim, o que poupa uma cópia só para tirá-la.
                    allocation.add_allocation_meta::<gst_video::VideoMeta>(None);
                    return true;
                }
                gst::Pad::query_default(pad, parent, query)
            })
            .build();
        // Daqui em diante, desistir desmonta o que já foi montado.
        let line = Self {
            scene: scene.clone(),
            elements,
            feed,
            drain,
            out,
        };
        line.connect(caps)?;
        Some(line)
    }

    fn connect(&self, caps: &gst::Caps) -> Option<()> {
        let (first, last) = (self.elements.first()?, self.elements.last()?);
        self.scene.add_many(&self.elements).ok()?;
        gst::Element::link_many(&self.elements).ok()?;
        self.feed.link(&first.static_pad("sink")?).ok()?;
        last.static_pad("src")?.link(&self.drain).ok()?;
        self.drain.set_active(true).ok()?;
        for element in self.elements.iter().rev() {
            element.sync_state_with_parent().ok()?;
        }
        self.feed.set_active(true).ok()?;
        let segment = gst::FormattedSegment::<gst::ClockTime>::new();
        let events = [
            gst::event::StreamStart::new("imagem"),
            gst::event::Caps::new(caps),
            gst::event::Segment::new(&segment),
        ];
        let taken = events.into_iter().all(|event| self.feed.push_event(event));
        taken.then_some(())
    }

    /// O elemento que faz o trabalho, o primeiro da fila.
    pub(super) fn head(&self) -> Option<&gst::Element> {
        self.elements.first()
    }

    /// Entrega um quadro. Falso se a fila quebrou.
    pub(super) fn push(&self, buffer: gst::Buffer) -> bool {
        self.feed.push(buffer).is_ok()
    }

    /// Manda um pedido para trás, a quem produz o que sai daqui.
    pub(super) fn ask(&self, event: gst::Event) -> bool {
        self.drain.push_event(event)
    }

    /// O próximo quadro que saiu, com espera por quem trabalha em outra thread.
    pub(super) fn pull(&self, patience: Duration) -> Option<gst::Buffer> {
        let ready = self.out.lock();
        let empty = |ready: &mut VecDeque<gst::Buffer>| ready.is_empty();
        let (mut ready, _) = self
            .out
            .news
            .wait_timeout_while(ready, patience, empty)
            .unwrap_or_else(PoisonError::into_inner);
        ready.pop_front()
    }

    /// A forma do que sai daqui.
    pub(super) fn caps(&self) -> Option<gst::Caps> {
        self.drain.current_caps()
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        // Parar os elementos antes de separá-los solta quem estivesse esperando um deles.
        let _ = self.feed.set_active(false);
        for element in &self.elements {
            element.set_locked_state(true);
            let _ = element.set_state(gst::State::Null);
        }
        let _ = self.drain.set_active(false);
        let _ = self.scene.remove_many(&self.elements);
    }
}
