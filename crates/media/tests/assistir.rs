//! A fila entre a conexão e a janela.

use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::task::{Context, Poll, Waker};
use std::thread;
use std::time::{Duration, Instant};

use kkvm_media::{Coded, Colors, Layout, Matrix, Picture, Planes, Reel, Watched, Watching};

const MS: Duration = Duration::from_millis(1);

fn frame(number: u8, key: bool, at: Instant) -> Coded {
    Coded {
        key,
        at,
        bytes: Arc::new([number]),
    }
}

/// Conta quantas imagens ainda ocupam memória.
struct Pixels(Arc<AtomicUsize>, Vec<(Vec<u8>, usize)>);

impl Pixels {
    fn picture(alive: &Arc<AtomicUsize>, luma: u8) -> Picture {
        alive.fetch_add(1, Relaxed);
        let planes = vec![(vec![luma; 4], 2), (vec![128; 2], 2)];
        Picture {
            width: 2,
            height: 2,
            layout: Layout::Nv12,
            colors: Colors {
                matrix: Matrix::Bt709,
                full: false,
            },
            planes: Arc::new(Self(alive.clone(), planes)),
        }
    }
}

impl Planes for Pixels {
    fn plane(&self, index: usize) -> kkvm_media::Plane<'_> {
        self.1.plane(index)
    }
}

impl Drop for Pixels {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Relaxed);
    }
}

fn news(watching: &Watching) -> Option<Watched> {
    let mut next = pin!(watching.next());
    match next.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(watched) => Some(watched),
        Poll::Pending => None,
    }
}

fn take(reel: &Reel, count: usize) -> Vec<u8> {
    (0..count)
        .map(|_| reel.next().expect("quadro").bytes[0])
        .collect()
}

#[test]
fn a_imagem_comeca_por_um_quadro_que_se_decodifica_sozinho() {
    let (watching, reel) = Watching::new(|| {});
    let start = Instant::now();
    watching.push(frame(1, false, start), 1.into(), true);
    assert_eq!(news(&watching), Some(Watched::NeedKey));
    // O pedido não se repete a cada quadro.
    watching.push(frame(2, false, start + 100 * MS), 2.into(), true);
    assert_eq!(news(&watching), None);
    watching.push(frame(3, false, start + 250 * MS), 3.into(), true);
    assert_eq!(news(&watching), Some(Watched::NeedKey));
    watching.push(frame(4, true, start + 260 * MS), 4.into(), false);
    watching.push(frame(5, false, start + 270 * MS), 5.into(), true);
    assert_eq!(news(&watching), None);
    assert_eq!(take(&reel, 2), [4, 5]);
}

#[test]
fn depois_de_uma_falta_nada_e_decodificado_ate_recomecar() {
    let (watching, reel) = Watching::new(|| {});
    let start = Instant::now();
    watching.push(frame(1, true, start), 1.into(), true);
    watching.push(frame(2, false, start + 20 * MS), 2.into(), false);
    assert_eq!(news(&watching), Some(Watched::NeedKey));
    // O que esperava também sai: quem atrasa mostra o passado.
    watching.push(frame(3, false, start + 40 * MS), 3.into(), true);
    watching.push(frame(4, true, start + 60 * MS), 4.into(), true);
    assert_eq!(take(&reel, 1), [4]);

    reel.reject();
    assert_eq!(news(&watching), Some(Watched::NeedKey));
    watching.push(frame(5, false, start + 80 * MS), 5.into(), true);
    watching.push(frame(6, true, start + 100 * MS), 6.into(), true);
    assert_eq!(take(&reel, 1), [6]);
}

#[test]
fn um_decodificador_lento_pula_para_o_presente() {
    let (watching, reel) = Watching::new(|| {});
    let start = Instant::now();
    for n in 1..=3 {
        watching.push(frame(n, n == 1, start), n.into(), true);
    }
    assert_eq!(news(&watching), None);
    watching.push(frame(4, false, start), 4.into(), true);
    assert_eq!(news(&watching), Some(Watched::NeedKey));
    watching.push(frame(5, true, start), 5.into(), true);
    assert_eq!(take(&reel, 1), [5]);
    // Um quadro que começa de novo dispensa os que ainda esperavam.
    watching.push(frame(6, false, start), 6.into(), true);
    watching.push(frame(7, true, start), 7.into(), true);
    assert_eq!(take(&reel, 1), [7]);
}

#[test]
fn so_a_imagem_mais_nova_ocupa_memoria_e_o_fim_a_apaga() {
    let alive = Arc::new(AtomicUsize::new(0));
    let drawn = Arc::new(AtomicUsize::new(0));
    let count = drawn.clone();
    let (watching, reel) = Watching::new(move || {
        count.fetch_add(1, Relaxed);
    });
    let screen = watching.screen();
    assert!(screen.latest().is_none() && watching.last().is_none());
    for luma in 1..=5 {
        reel.show(Pixels::picture(&alive, luma));
    }
    assert_eq!(alive.load(Relaxed), 1);
    assert_eq!(drawn.load(Relaxed), 5);
    let (number, picture) = screen.latest().expect("imagem");
    assert_eq!((number, picture.planes.plane(0).bytes[0]), (5, 5));
    assert!(watching.last().is_some());
    drop(picture);

    drop(watching);
    assert!(screen.latest().is_none());
    assert_eq!((alive.load(Relaxed), drawn.load(Relaxed)), (0, 6));
    // O decodificador ainda termina um quadro atrasado, e ele não aparece.
    reel.show(Pixels::picture(&alive, 9));
    assert!(screen.latest().is_none());
    assert_eq!((alive.load(Relaxed), drawn.load(Relaxed)), (0, 6));
    assert!(reel.next().is_none());
}

/// Um clique só vale em uma imagem de depois de o monitor mudar.
#[test]
fn a_imagem_so_mostra_o_lugar_novo_depois_do_ultimo_quadro_do_antigo() {
    let alive = Arc::new(AtomicUsize::new(0));
    let (watching, reel) = Watching::new(|| {});
    let start = Instant::now();
    let current = || watching.last().expect("imagem").current;
    let next = |number: u8, time: u32| {
        let before = watching.last();
        watching.push(frame(number, number == 1, start), time, true);
        assert!(reel.next().is_some());
        // Enquanto o quadro novo é aberto, a janela ainda mostra a imagem anterior.
        assert_eq!(watching.last(), before);
        reel.show(Pixels::picture(&alive, 0));
        current()
    };
    watching.moved(0);
    assert!(next(1, 1));
    // O tempo dá a volta em treze horas, e a imagem que já valia continua valendo.
    assert!(next(2, u32::MAX / 2 + 10));
    assert!(next(3, u32::MAX - 1));
    watching.moved(3);
    assert!(!current());
    assert!(!next(4, 3));
    assert!(next(5, 9));
    // O aviso que chega depois da imagem nova não a estraga.
    watching.moved(5);
    assert!(current());
}

#[test]
fn encerrar_solta_o_decodificador_que_espera() {
    let (watching, reel) = Watching::new(|| {});
    let decoder = thread::spawn(move || reel.next().is_none());
    thread::sleep(20 * MS);
    drop(watching);
    assert!(decoder.join().expect("decodificador"));
}

#[test]
fn um_decodificador_que_some_e_uma_falha_e_apaga_a_imagem() {
    let alive = Arc::new(AtomicUsize::new(0));
    let (watching, reel) = Watching::new(|| {});
    let screen = watching.screen();
    reel.show(Pixels::picture(&alive, 1));
    let decoder = thread::spawn(move || {
        let _reel = reel;
        panic!("falha de propósito");
    });
    assert!(decoder.join().is_err());
    assert_eq!(news(&watching), Some(Watched::Failed));
    assert!(screen.latest().is_none());
    assert_eq!(alive.load(Relaxed), 0);
}

#[test]
fn registros_nao_levam_pedacos_da_tela() {
    let alive = Arc::new(AtomicUsize::new(0));
    let coded = Coded {
        key: true,
        at: Instant::now(),
        bytes: Arc::from(*b"segredo"),
    };
    assert_eq!(format!("{coded:?}"), "Coded(sozinho, 7 bytes)");
    let picture = Pixels::picture(&alive, 7);
    assert_eq!(format!("{picture:?}"), "Picture(2 × 2)");
}

#[test]
fn cada_plano_tem_o_tamanho_da_sua_cor() {
    assert_eq!(Layout::Nv12.size(0, 5, 3), (5, 3));
    assert_eq!(Layout::Nv12.size(1, 5, 3), (6, 2));
    assert_eq!(Layout::I420.size(2, 5, 3), (3, 2));
    assert_eq!((Layout::Nv12.planes(), Layout::I420.planes()), (2, 3));
}
