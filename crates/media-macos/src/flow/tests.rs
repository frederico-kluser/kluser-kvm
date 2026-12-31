//! O laço com um sistema de mentira: uma imagem é um número, e o quadro dela leva esse número.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use kkvm_media::{Shared, Sharing};

use super::*;
use crate::comum::{LONG, now, until, wait};

const DESK: Place = Place {
    x: 0.0,
    y: 0.0,
    width: 1_280.0,
    height: 720.0,
    scale: 1.0,
};
/// A mesma tela, em outro lugar da mesa.
const MOVED: Place = Place {
    x: -1_280.0,
    ..DESK
};
/// A mesma tela, com outra proporção.
const TALL: Place = Place {
    height: 1_024.0,
    ..DESK
};
/// Uma tela que o sistema não reconhece.
const LOST: Place = Place { y: 7.0, ..DESK };

#[derive(Default)]
struct Fake {
    source_gone: AtomicBool,
    /// Quantos quadros ainda vão falhar.
    faults: AtomicUsize,
    forms: Mutex<Vec<Form>>,
    opened: Mutex<Vec<(u32, u32)>>,
}

struct Press {
    stage: Arc<Fake>,
    failed: AtomicBool,
}

impl Stage for Arc<Fake> {
    type Image = u8;
    type Encoder = Press;

    fn request(&self, form: Form) {
        let mut forms = self.forms.lock().expect("sem pânico");
        if forms.last() != Some(&form) {
            forms.push(form);
        }
    }

    fn locate(&self, place: Place) -> Result<Option<Area>, End> {
        if self.source_gone.load(Relaxed) {
            return Err(End::SourceGone);
        }
        Ok((place != LOST).then(|| place.area()))
    }

    fn open(&self, size: (u32, u32), _: Quality) -> Option<Press> {
        self.opened.lock().expect("sem pânico").push(size);
        Some(Press {
            stage: self.clone(),
            failed: AtomicBool::new(false),
        })
    }
}

impl Encoder for Press {
    type Image = u8;

    fn tune(&mut self, _: Quality) {}

    fn has_failed(&self) -> bool {
        self.failed.load(Relaxed)
    }

    fn encode(
        &self,
        image: &u8,
        key: bool,
        at: Instant,
        done: impl FnOnce(Coded) + Send + 'static,
    ) {
        let faults = &self.stage.faults;
        if faults
            .fetch_update(Relaxed, Relaxed, |left| left.checked_sub(1))
            .is_ok()
        {
            return self.failed.store(true, Relaxed);
        }
        let bytes = Arc::new([*image]);
        done(Coded { key, at, bytes });
    }
}

/// Um compartilhamento, com o laço em outra thread.
struct Show {
    stage: Arc<Fake>,
    slot: Arc<Slot<News<u8>>>,
    sharing: Sharing,
    flow: JoinHandle<Result<(), End>>,
}

impl Show {
    /// Começa com a imagem 1 já na tela.
    fn new() -> Self {
        let slot = Arc::new(Slot::new());
        slot.put(shot(1, DESK));
        Self::start(slot)
    }

    fn start(slot: Arc<Slot<News<u8>>>) -> Self {
        let (sharing, outlet) = Sharing::new();
        let stage = Arc::new(Fake::default());
        let (theirs, images) = (stage.clone(), slot.clone());
        let flow = thread::spawn(move || run(&theirs, &outlet, &images));
        Self {
            stage,
            slot,
            sharing,
            flow,
        }
    }

    /// Até o primeiro quadro.
    fn begun() -> (Self, Coded) {
        let show = Self::new();
        assert_eq!(show.chosen(Some(DESK.area())), []);
        let first = show.frame();
        assert_eq!((first.bytes[0], first.key), (1, true));
        (show, first)
    }

    fn put(&self, image: u8, place: Place) {
        self.slot.put(shot(image, place));
    }

    fn next(&self) -> Shared {
        wait(LONG, self.sharing.next(true))
    }

    /// Espera este lugar, e responde que quem assiste já sabe dele. Devolve os quadros que ainda vieram do
    /// lugar anterior.
    fn chosen(&self, area: Option<Area>) -> Vec<u8> {
        let mut old = Vec::new();
        loop {
            match self.next() {
                Shared::Frame(frame) => old.push(frame.bytes[0]),
                Shared::Chosen(new) if new == area => break,
                other => panic!("{other:?}"),
            }
        }
        self.sharing.begin();
        old
    }

    fn frame(&self) -> Coded {
        match self.next() {
            Shared::Frame(frame) => frame,
            other => panic!("{other:?}"),
        }
    }

    /// O primeiro quadro assim, depois dos que já estavam a caminho.
    fn frame_with(&self, wanted: impl Fn(&Coded) -> bool) -> Coded {
        let mut found = None;
        until(|| {
            found = Some(self.frame()).filter(&wanted);
            found.is_some()
        });
        found.expect("quadro")
    }

    fn frame_of(&self, image: u8) -> Coded {
        self.frame_with(|frame| frame.bytes[0] == image)
    }

    /// Se algum quadro está pronto.
    fn has_frame(&self) -> bool {
        now(self.sharing.next(true)).is_some()
    }

    /// Como o laço terminou. Os quadros prontos são levados, para ele não esperar pela rede.
    fn end(self) -> Result<(), End> {
        until(|| {
            self.has_frame();
            thread::sleep(Duration::from_millis(1));
            self.flow.is_finished()
        });
        self.flow.join().expect("sem pânico")
    }
}

fn shot(image: u8, place: Place) -> News<u8> {
    sized(image, place, place.size(Quality::FULL.pixels))
}

fn sized(image: u8, place: Place, size: (u32, u32)) -> News<u8> {
    Some(Shot {
        image,
        size,
        place,
        at: Instant::now(),
    })
}

#[test]
fn perda_da_autorizacao_encerra_mesmo_com_a_tela_parada() {
    let (show, _) = Show::begun();
    show.stage.source_gone.store(true, Relaxed);
    assert_eq!(show.end(), Err(End::SourceGone));
}

#[test]
fn cada_imagem_sai_uma_vez_e_so_a_primeira_se_abre_sozinha() {
    let (show, _) = Show::begun();
    for image in 2..=5 {
        show.put(image, DESK);
        assert!(!show.frame_of(image).key);
    }
    assert_eq!(
        *show.stage.opened.lock().expect("sem pânico"),
        [(1_280, 720)]
    );
}

#[test]
fn uma_rede_parada_nao_acumula_quadros() {
    let (show, _) = Show::begun();
    for image in 2..=50 {
        show.put(image, DESK);
        thread::sleep(Duration::from_millis(1));
    }
    // Os que já tinham a vez saem, e o seguinte é o mais novo.
    let ahead = (0..).take_while(|_| show.frame().bytes[0] != 50).count();
    assert!(ahead <= 2, "{ahead} quadros velhos");
}

#[test]
fn a_tela_parada_se_repete_devagar() {
    let (show, first) = Show::begun();
    let mut last = first.at;
    for _ in 0..3 {
        let again = show.frame();
        assert_eq!((again.bytes[0], again.key), (1, false));
        assert!(again.at - last >= STILL);
        last = again.at;
    }
}

#[test]
fn um_pedido_nao_espera_a_tela_mudar() {
    let (show, mut last) = Show::begun();
    // Uma máquina ocupada pode atrasar alguns, mas não todos.
    let quick = (0..20).any(|_| {
        show.sharing.refresh();
        let next = show.frame_with(|frame| frame.key);
        let waited = next.at - last.at;
        last = next;
        waited < STILL
    });
    assert!(quick);
}

#[test]
fn o_lugar_novo_e_dito_antes_da_imagem_dele() {
    let (show, _) = Show::begun();
    show.put(2, MOVED);
    let old = show.chosen(Some(MOVED.area()));
    assert!(old.iter().all(|image| *image == 1));
    assert_eq!(show.frame().bytes[0], 2);
    // Se ninguém sabe onde ela está, o lugar deixa de valer.
    show.put(3, LOST);
    show.chosen(None);
    assert_eq!(show.frame().bytes[0], 3);
}

#[test]
fn imagens_com_a_proporcao_antiga_nao_servem() {
    let (show, _) = Show::begun();
    let old = DESK.size(Quality::FULL.pixels);
    show.slot.put(sized(2, TALL, old));
    show.chosen(Some(TALL.area()));
    thread::sleep(2 * STILL);
    assert!(!show.has_frame());
    show.put(3, TALL);
    let next = show.frame();
    assert_eq!((next.bytes[0], next.key), (3, true));
    let size = |form: &Form| form.size;
    let forms = show.stage.forms.lock().expect("sem pânico");
    assert_eq!(
        forms.iter().map(size).collect::<Vec<_>>(),
        [old, (1_280, 1_024)]
    );
}

#[test]
fn outra_qualidade_muda_o_tamanho_pedido() {
    let (show, _) = Show::begun();
    let small = Quality {
        pixels: 640 * 360,
        rate: 30,
        ..Quality::FULL
    };
    show.sharing.tune(small);
    let wanted = Form {
        size: (640, 360),
        rate: 30,
    };
    until(|| {
        show.has_frame();
        thread::yield_now();
        show.stage.forms.lock().expect("sem pânico").last() == Some(&wanted)
    });
    show.slot.put(sized(2, DESK, (640, 360)));
    assert!(show.frame_of(2).key);
}

#[test]
fn uma_tela_apagada_nao_se_repete() {
    let (show, _) = Show::begun();
    show.slot.put(None);
    // O que já estava a caminho ainda chega.
    until(|| {
        show.has_frame();
        thread::yield_now();
        show.slot.is_empty()
    });
    while show.has_frame() {}
    thread::sleep(2 * STILL);
    assert!(!show.has_frame());
    show.put(2, DESK);
    assert_eq!(show.frame().bytes[0], 2);
}

#[test]
fn um_codificador_que_falha_logo_encerra() {
    let show = Show::new();
    show.stage.faults.store(usize::MAX, Relaxed);
    show.chosen(Some(DESK.area()));
    assert_eq!(show.end(), Err(End::Failed));
}

#[test]
fn um_codificador_que_falha_tarde_e_trocado() {
    let (show, _) = Show::begun();
    thread::sleep(SOON);
    show.stage.faults.store(1, Relaxed);
    show.frame_with(|frame| frame.key);
    assert_eq!(show.stage.opened.lock().expect("sem pânico").len(), 2);
}

#[test]
fn sem_imagem_nenhuma_a_captura_falhou() {
    let show = Show::start(Arc::new(Slot::new()));
    assert_eq!(show.end(), Err(End::Failed));
}

#[test]
fn fechar_a_captura_termina() {
    let (show, _) = Show::begun();
    show.slot.close();
    assert_eq!(show.end(), Ok(()));
}

#[test]
fn descartar_o_compartilhamento_termina() {
    let (show, _) = Show::begun();
    let Show { sharing, flow, .. } = show;
    drop(sharing);
    assert_eq!(flow.join().expect("sem pânico"), Ok(()));
}
