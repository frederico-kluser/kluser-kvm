//! Captura, codificador e decodificador de mentira, com o mesmo contrato dos de verdade.
//!
//! O seletor do sistema é respondido por quem ensaia. A tela é de uma cor só, e cada quadro leva essa cor e um
//! número, em um formato que passa pela conexão como o de um codificador real. Um quadro que depende de outro
//! que se perdeu não abre, como em qualquer vídeo.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use kkvm_media::{
    Area, Closer, Coded, Colors, End, Format, Layout, Matrix, Outlet, Picture, Quality, Reel,
    STILL, Studio, fit,
};

/// Tamanho da imagem de um monitor sem lugar conhecido, em pixels. As outras têm a forma do monitor e a mesma
/// área.
const SIZE: (u32, u32) = (320, 180);
/// Bytes de um quadro, para ele ocupar mais de um pacote.
const WEIGHT: usize = 3_000;

/// O que um computador simulado mostra e abre.
#[derive(Clone)]
pub struct Projector(Arc<Booth>);

struct Booth {
    state: Mutex<State>,
    /// Algo mudou na tela, ou alguém encerrou.
    changed: Condvar,
}

struct State {
    encodes: Vec<Format>,
    decodes: Vec<Format>,
    shares: Vec<Share>,
    opened: u32,
    /// Cor da tela, e quantas vezes ela mudou.
    shade: u8,
    version: u64,
    frozen: bool,
    /// As imagens saem deitadas quando o monitor está em pé, e o contrário.
    distorted: bool,
    broken: bool,
    /// Quanto cada quadro demora da captura até ficar pronto.
    lag: Duration,
    /// O que se pediu no último quadro.
    asked: Option<(Format, Quality)>,
    encoding: usize,
    decoding: usize,
}

/// Um seletor aberto ou uma captura em curso.
struct Share {
    number: u32,
    format: Format,
    outlet: Outlet,
    chosen: bool,
    size: (u32, u32),
}

impl Default for Projector {
    fn default() -> Self {
        let state = State {
            encodes: vec![Format::H264, Format::Vp8],
            decodes: vec![Format::H264, Format::Vp8],
            shares: Vec::new(),
            opened: 0,
            shade: 128,
            version: 0,
            frozen: false,
            distorted: false,
            broken: false,
            lag: Duration::ZERO,
            asked: None,
            encoding: 0,
            decoding: 0,
        };
        Self(Arc::new(Booth {
            state: Mutex::new(state),
            changed: Condvar::new(),
        }))
    }
}

impl Projector {
    /// Troca o que este computador comprime e abre. Só vale antes de o motor começar.
    pub fn speaks(&self, encodes: &[Format], decodes: &[Format]) {
        let mut state = self.0.lock();
        (state.encodes, state.decodes) = (encodes.to_vec(), decodes.to_vec());
    }

    /// Se há um seletor à espera da pessoa.
    pub fn is_asking(&self) -> bool {
        self.0.lock().shares.last().is_some_and(|s| !s.chosen)
    }

    /// Quantos seletores já se abriram.
    pub fn pickers(&self) -> u32 {
        self.0.lock().opened
    }

    /// A pessoa escolhe o monitor que ocupa este lugar. De novo, o monitor mudou de lugar ou de tamanho.
    pub fn choose(&self, area: Option<Area>) {
        let mut state = self.0.lock();
        let share = state.shares.last_mut().expect("seletor aberto");
        let first = !std::mem::replace(&mut share.chosen, true);
        share.size = area.map_or(SIZE, |a| fit(a.width, a.height, SIZE.0 * SIZE.1));
        let (number, format, outlet) = (share.number, share.format, share.outlet.clone());
        state.encoding += usize::from(first);
        drop(state);
        outlet.chosen(area);
        // Quem comprime larga a vez antiga e pede outra.
        self.0.change(|state| state.version += 1);
        if first {
            let booth = Arc::clone(&self.0);
            std::thread::spawn(move || booth.encode(number, format, &outlet));
        }
    }

    /// A pessoa fecha o seletor ou para pelo sistema, ou a captura acaba por outro motivo.
    pub fn end(&self, why: End) {
        let state = self.0.lock();
        let outlet = state.shares.last().expect("captura").outlet.clone();
        drop(state);
        outlet.end(why);
    }

    /// Muda a cor da tela.
    pub fn paint(&self, shade: u8) {
        self.0.change(|state| {
            state.shade = shade;
            state.version += 1;
        });
    }

    /// Trava a captura sem que ela perceba, ou destrava.
    pub fn freeze(&self, frozen: bool) {
        self.0.change(|state| state.frozen = frozen);
    }

    /// Mostra as imagens deitadas em vez de em pé, como uma captura que não acompanha a rotação, ou volta ao
    /// certo.
    pub fn distort(&self, distorted: bool) {
        self.0.change(|state| {
            state.distorted = distorted;
            state.version += 1;
        });
    }

    /// Os quadros passam a ficar prontos com este atraso, como em um computador que não acompanha a própria tela.
    pub fn lag(&self, lag: Duration) {
        self.0.lock().lag = lag;
    }

    /// Formato e qualidade pedidos no último quadro.
    pub fn asked(&self) -> Option<(Format, Quality)> {
        self.0.lock().asked
    }

    /// Faz o decodificador parar no próximo quadro.
    pub fn break_decoder(&self) {
        self.0.lock().broken = true;
    }

    /// Seletores e capturas abertos, codificadores e decodificadores em uso.
    pub fn in_use(&self) -> [usize; 3] {
        let state = self.0.lock();
        [state.shares.len(), state.encoding, state.decoding]
    }
}

impl Studio for Projector {
    fn supports_direct_display(&self) -> bool {
        true
    }

    fn primary_display(&self, _: bool) -> Result<[u8; 16], End> {
        Ok([1; 16])
    }

    fn share_display(&self, format: Format, outlet: Outlet, display: [u8; 16]) -> Closer {
        if self.primary_display(false) != Ok(display) {
            outlet.end(End::SourceGone);
            return Closer::new(|| ());
        }
        let closer = self.share(format, outlet);
        self.choose(Some(Area {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        }));
        closer
    }

    fn encodes(&self) -> Vec<Format> {
        self.0.lock().encodes.clone()
    }

    fn decodes(&self) -> Vec<Format> {
        self.0.lock().decodes.clone()
    }

    fn share(&self, format: Format, outlet: Outlet) -> Closer {
        let mut state = self.0.lock();
        state.opened += 1;
        let number = state.opened;
        state.shares.push(Share {
            number,
            format,
            outlet,
            chosen: false,
            size: SIZE,
        });
        drop(state);
        let booth = Arc::clone(&self.0);
        Closer::new(move || {
            booth.change(|state| state.shares.retain(|s| s.number != number));
        })
    }

    fn watch(&self, _: Format, reel: Reel) {
        self.0.lock().decoding += 1;
        let booth = Arc::clone(&self.0);
        std::thread::spawn(move || booth.decode(reel));
    }
}

impl Booth {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.lock());
        self.changed.notify_all();
    }

    fn encode(&self, number: u32, format: Format, outlet: &Outlet) {
        let (mut count, mut last) = (0, None);
        while let Some(turn) = outlet.turn() {
            let still = Instant::now() + STILL;
            let mut state = self.lock();
            while state.shares.iter().any(|s| s.number == number) {
                let left = still.saturating_duration_since(Instant::now());
                let news = turn.key || last != Some(state.version) || left.is_zero();
                if news && !state.frozen {
                    break;
                }
                // Travada, só o fim ou alguém que a destrave a acorda.
                let wait = if state.frozen { STILL } else { left };
                let (next, _) = self
                    .changed
                    .wait_timeout(state, wait)
                    .unwrap_or_else(PoisonError::into_inner);
                state = next;
            }
            last = Some(state.version);
            state.asked = Some((format, turn.quality));
            let share = state.shares.iter().find(|s| s.number == number);
            let (shade, (w, h)) = (state.shade, share.map_or(SIZE, |s| s.size));
            let size = if state.distorted { (h, w) } else { (w, h) };
            let at = Instant::now() - state.lag;
            drop(state);
            count += 1;
            let bytes = coded(format, turn.key, count, shade, size);
            let key = turn.key;
            turn.give(Coded { key, at, bytes });
        }
        self.lock().encoding -= 1;
    }

    fn decode(&self, reel: Reel) {
        let mut last = None;
        while let Some(frame) = reel.next() {
            if self.lock().broken {
                break;
            }
            let (count, shade, size) = open(&frame);
            if frame.key || last.is_some_and(|last| last + 1 == count) {
                last = Some(count);
                reel.show(picture(shade, size));
            } else {
                last = None;
                reel.reject();
            }
        }
        // Se ainda havia o que assistir, sumir assim é falhar.
        drop(reel);
        self.lock().decoding -= 1;
    }
}

/// Um quadro com a cor, o número e o tamanho dele, e recheio até o peso de um quadro pequeno.
fn coded(format: Format, key: bool, count: u32, shade: u8, size: (u32, u32)) -> Arc<[u8]> {
    // Nada aqui se parece com o código que separa as partes do H.264.
    let mut content = vec![shade];
    for value in [count, size.0, size.1] {
        content.extend((0..4).map(|n| (value >> (7 * n)) as u8 | 0x80));
    }
    content.resize(WEIGHT, 0xFF);
    let bytes = match (format, key) {
        // O primeiro bit de um quadro VP8 diz se ele depende do anterior.
        (Format::Vp8, _) => [vec![u8::from(!key)], content].concat(),
        (Format::H264, true) => [
            &[0, 0, 0, 1, 0x67, 0x64, 0x80, 0x2A, 0xAC][..],
            &[0, 0, 0, 1, 0x68, 0xEE, 0x3C],
            &[0, 0, 0, 1, 0x65],
            &content,
        ]
        .concat(),
        (Format::H264, false) => [&[0, 0, 0, 1, 0x41][..], &content].concat(),
    };
    bytes.into()
}

/// O número, a cor e o tamanho de um quadro, que vêm antes do recheio.
fn open(frame: &Coded) -> (u32, u8, (u32, u32)) {
    let start = frame.bytes.len() - WEIGHT;
    let content = &frame.bytes[start..];
    let [count, width, height] = [1, 5, 9].map(|at| {
        let digits = content[at..at + 4].iter().rev();
        digits.fold(0, |all, digit| (all << 7) | u32::from(digit & 0x7F))
    });
    (count, content[0], (width, height))
}

fn picture(shade: u8, (width, height): (u32, u32)) -> Picture {
    let plane = |index, value: u8| {
        let (stride, rows) = Layout::I420.size(index, width, height);
        (vec![value; stride * rows], stride)
    };
    Picture {
        width,
        height,
        layout: Layout::I420,
        colors: Colors {
            matrix: Matrix::Bt601,
            full: true,
        },
        planes: Arc::new(vec![plane(0, shade), plane(1, 128), plane(2, 128)]),
    }
}
