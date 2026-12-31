//! Da captura aos quadros, pelo contrato. O seletor tem ensaio próprio: aqui o que se mostra já vem escolhido.

use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Wake};
use std::thread::{Thread, current, park_timeout};

use kkvm_media::{Area, Closer, Coded, End, Format, Quality, STILL, Shared, Sharing, Studio};
use windows::Graphics::Capture::GraphicsCaptureItem;
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D11::D3D11_CREATE_DEVICE_BGRA_SUPPORT;
use windows::Win32::Graphics::Direct3D11on12::D3D11On12CreateDevice;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_QUEUE_DESC, D3D12CreateDevice, ID3D12CommandQueue, ID3D12Device5,
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory4};
use windows::Win32::System::Power::{
    CallNtPowerInformation, ES_DISPLAY_REQUIRED, EXECUTION_STATE, SystemExecutionState,
};
use windows::core::Interface;

use super::canvas::{Canvas, monitor};
use super::capture::on_screen;
use super::*;
use crate::annexb;
use crate::place::Monitor;
use crate::win::capture::{Capture, Source};
use crate::win::decoder::Decoder;
use crate::win::monitors::pretend;
use crate::win::share::{Line, capture, present};
use crate::win::{System, start};

const PLACE: Area = Area {
    x: 60,
    y: 80,
    width: 640,
    height: 360,
};

/// Espera um acontecimento do contrato, com prazo.
pub fn wait<T>(event: impl Future<Output = T>, limit: Duration) -> Option<T> {
    struct Bell(Thread);
    impl Wake for Bell {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Arc::new(Bell(current())).into();
    let mut event = pin!(event);
    let until = Instant::now() + limit;
    loop {
        if let Poll::Ready(value) = event.as_mut().poll(&mut Context::from_waker(&waker)) {
            return Some(value);
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        park_timeout(left);
    }
}

/// O lado do motor: recebe os quadros e os abre, como o outro computador faria.
pub struct Show {
    pub sharing: Sharing,
    pub closer: Option<Closer>,
    decoder: Decoder,
}

impl Show {
    /// Mostra algo já escolhido.
    pub fn of(item: GraphicsCaptureItem) -> Self {
        Self::with(|outlet| {
            start(outlet, move |outlet, line| {
                present(item, Gpu::open, outlet, line)
            })
        })
    }

    pub fn with(open: impl FnOnce(kkvm_media::Outlet) -> Closer) -> Self {
        let (sharing, outlet) = Sharing::new();
        Self {
            closer: Some(open(outlet)),
            sharing,
            decoder: Decoder::software().expect("decodificador"),
        }
    }

    #[track_caller]
    pub fn next(&self) -> Shared {
        wait(self.sharing.next(true), Duration::from_secs(10)).expect("novidade em 10 s")
    }

    /// O próximo quadro. Avisos de lugar no caminho ficam em `None`: aqui ninguém os espera.
    #[track_caller]
    pub fn frame(&self) -> Coded {
        match self.next() {
            Shared::Frame(frame) => frame,
            other => panic!("um quadro, e não {other:?}"),
        }
    }

    #[track_caller]
    pub fn open(&mut self, frame: &Coded) -> Picture {
        let picture = self.decoder.open(&frame.bytes).expect("decodificador vivo");
        picture.expect("abre na hora")
    }

    /// Recebe quadros até vir outra coisa.
    #[track_caller]
    pub fn after_frames(&mut self) -> Shared {
        let started = Instant::now();
        loop {
            // Quando Show::of recebe o item pronto, foi esta thread que o criou.
            assert!(crate::win::capture::dispatch());
            match self.next() {
                Shared::Frame(frame) => drop(self.open(&frame)),
                other => return other,
            }
            assert!(started.elapsed() < Duration::from_secs(10), "só quadros");
        }
    }

    /// Recebe quadros até a cena `wanted` aparecer. Devolve o primeiro que a mostra.
    #[track_caller]
    pub fn wait_for(&mut self, wanted: u32) -> Coded {
        let started = Instant::now();
        loop {
            let frame = self.frame();
            let picture = self.open(&frame);
            let seen = number(&picture);
            if seen == Ok(wanted) {
                return frame;
            }
            let late = started.elapsed() > Duration::from_secs(5);
            assert!(!late, "a cena {wanted} não apareceu: {seen:?}");
        }
    }
}

#[test]
fn o_que_muda_na_tela_chega_em_quadros() {
    let Some(_turn) = screen() else { return };
    let canvas = Canvas::open("Ensaio do compartilhamento", PLACE);
    canvas.show(1);
    let mut show = Show::of(canvas.item());
    // Uma janela não tem lugar: o ponteiro de quem controla fica relativo.
    assert_eq!(show.next(), Shared::Chosen(None));
    show.sharing.begin();
    let first = show.frame();
    assert!(first.key, "o primeiro se decodifica sozinho");
    let picture = show.open(&first);
    assert_eq!((picture.width, picture.height), (PLACE.width, PLACE.height));
    assert_eq!(number(&picture), Ok(1));
    for n in 2..30 {
        let painted = Instant::now();
        canvas.show(n);
        let frame = show.wait_for(n);
        assert!(!frame.key, "quadro-chave só quando pedido");
        assert!(
            frame.at + Duration::from_millis(100) > painted,
            "a hora é a da captura"
        );
    }
}

/// Uma tela parada se repete, para o outro lado saber que a conexão vive. Um pedido de quadro-chave não espera
/// uma mudança na tela.
#[test]
fn a_tela_parada_se_repete() {
    let Some(_turn) = screen() else { return };
    let canvas = Canvas::open("Ensaio do compartilhamento", PLACE);
    canvas.show(7);
    let mut show = Show::of(canvas.item());
    assert_eq!(show.next(), Shared::Chosen(None));
    show.sharing.begin();
    show.wait_for(7);
    // O sistema ainda pode dar uma ou duas imagens iguais logo depois de abrir.
    let settled = Instant::now() + Duration::from_millis(600);
    while Instant::now() < settled {
        let frame = show.frame();
        show.open(&frame);
    }
    let mut last = show.frame();
    show.open(&last);
    let gaps = (0..6).map(|_| {
        let frame = show.frame();
        assert!(!frame.key);
        assert_eq!(number(&show.open(&frame)), Ok(7));
        let gap = frame.at - last.at;
        assert!(gap > STILL - Duration::from_millis(60), "{gap:?}");
        last = frame;
        gap
    });
    // O menor: uma máquina ocupada atrasa um ou outro.
    let least = gaps.min().expect("seis");
    assert!(least < STILL * 2, "{least:?}");
    // Um pedido no meio da espera é atendido logo depois dela, sem outra.
    let gaps = (0..5).filter_map(|_| {
        show.sharing.refresh();
        let (one, two) = (show.frame(), show.frame());
        show.open(&one);
        show.open(&two);
        assert!(one.key || two.key, "o pedido se perdeu");
        two.key.then(|| two.at - one.at)
    });
    let least = gaps.min().expect("um pedido no meio da espera");
    report(format_args!("pedido de quadro-chave atendido em {least:?}"));
    assert!(least < STILL / 2, "{least:?}");
}

/// Dois segundos sem poder mandar nada: só os quadros já comprimidos são velhos, e o seguinte é de agora.
#[test]
fn a_rede_parada_nao_acumula() {
    let Some(_turn) = screen() else { return };
    let canvas = Arc::new(Canvas::open("Ensaio do compartilhamento", PLACE));
    let mut show = Show::of(canvas.item());
    assert_eq!(show.next(), Shared::Chosen(None));
    show.sharing.begin();
    let moving = canvas.animate();
    for _ in 0..30 {
        let frame = show.frame();
        show.open(&frame);
    }
    let before = moving.shown();
    sleep(Duration::from_secs(2));
    let back = Instant::now();
    let missed = moving.shown() - before;
    let (mut old, mut fresh) = (0, None);
    while fresh.is_none() {
        let frame = show.frame();
        let seen = number(&show.open(&frame));
        if back.saturating_duration_since(frame.at) > Duration::from_millis(500) {
            old += 1;
        } else {
            fresh = Some((frame, seen));
        }
    }
    let (frame, seen) = fresh.expect("quadro");
    let behind = moving.shown() - seen.expect("cena inteira");
    report(format_args!(
        "rede parada 2 s, com {missed} imagens: {old} quadros de antes, e depois um de {:?} antes da volta, {behind} imagens atrás",
        back.saturating_duration_since(frame.at)
    ));
    assert!(old <= 2, "{old} quadros velhos");
    assert!(behind < missed / 2, "{behind} imagens atrás, de {missed}");
}

/// Menos taxa não recomeça o vídeo. Menos pixels recomeça, no mesmo quadro em que o tamanho muda.
#[test]
fn a_qualidade_muda_no_meio() {
    let Some(_turn) = screen() else { return };
    let canvas = Canvas::open("Ensaio do compartilhamento", PLACE);
    canvas.show(1);
    Canvas::settle();
    let mut show = Show::of(canvas.item());
    assert_eq!(show.next(), Shared::Chosen(None));
    show.sharing.begin();
    show.wait_for(1);
    let mut n = 1;
    for (bitrate, pixels, size) in [
        (1_000_000, Quality::FULL.pixels, (640, 360)),
        (1_000_000, 480 * 270, (480, 270)),
        (500_000, 480 * 270, (480, 270)),
        (12_000_000, Quality::FULL.pixels, (640, 360)),
    ] {
        let rate = 60;
        show.sharing.tune(Quality {
            bitrate,
            rate,
            pixels,
        });
        let (mut before, mut changes) = (None, 0);
        // Quem já tinha a vez ainda usa a qualidade anterior.
        for _ in 0..12 {
            n += 1;
            canvas.show(n);
            let frame = show.frame();
            let picture = show.open(&frame);
            let now = (picture.width, picture.height);
            if before.is_some_and(|before| before != now) {
                changes += 1;
                assert!(frame.key, "outro tamanho começa com um quadro-chave");
            } else if before.is_some() {
                assert!(!frame.key, "quadro-chave sem necessidade");
            }
            assert!(number(&picture).is_ok());
            before = Some(now);
        }
        assert_eq!(before, Some(size));
        assert!(changes <= 1);
    }
}

/// A janela muda de tamanho enquanto é mostrada.
#[test]
fn a_janela_esticada_continua_a_vista() {
    let Some(_turn) = screen() else { return };
    let canvas = Canvas::open("Ensaio do compartilhamento", PLACE);
    canvas.show(1);
    let mut show = Show::of(canvas.item());
    assert_eq!(show.next(), Shared::Chosen(None));
    show.sharing.begin();
    show.wait_for(1);
    for (n, (width, height)) in (2..).zip([(800, 600), (321, 201), (900, 640), (640, 360)]) {
        canvas.place(Area {
            width,
            height,
            ..PLACE
        });
        canvas.show(n);
        let frame = show.wait_for(n);
        let after = show.frame();
        let picture = show.open(&after);
        assert_eq!(
            (picture.width, picture.height),
            kkvm_media::fit(width, height, Quality::FULL.pixels),
            "a partir de {:?}",
            frame.at
        );
    }
    // Maior que o monitor, a imagem ainda tem o tamanho da janela.
    canvas.place(Area {
        width: 1_280,
        height: 800,
        ..PLACE
    });
    let started = Instant::now();
    loop {
        let frame = show.frame();
        let picture = show.open(&frame);
        if (picture.width, picture.height) == (1_280, 800) {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(5));
    }
    // Esticada sem parar, ela ainda aparece.
    let mut seen = 0;
    let stretching = Instant::now();
    while stretching.elapsed() < Duration::from_secs(2) {
        let extra = stretching.elapsed().as_millis() as u32 / 10;
        canvas.place(Area {
            width: 500 + extra,
            height: 300 + extra,
            ..PLACE
        });
        if let Some(Shared::Frame(frame)) = wait(show.sharing.next(true), Duration::from_millis(20))
        {
            show.open(&frame);
            seen += 1;
        }
    }
    report(format_args!("janela esticada por 2 s: {seen} quadros"));
    assert!(seen >= 10, "{seen} quadros");
}

/// O monitor diz o lugar dele, nas mesmas unidades do adaptador de entrada.
#[test]
fn o_monitor_diz_o_lugar() {
    let Some(_turn) = screen() else { return };
    let (item, area) = monitor();
    let canvas = Canvas::open("Ensaio do compartilhamento", area);
    canvas.show(5);
    let mut show = Show::of(item);
    assert_eq!(show.next(), Shared::Chosen(Some(area)));
    show.sharing.begin();
    show.wait_for(5);
}

/// Outros monitores, ou outro branco, até ser descartado. A captura continua a do monitor de verdade.
struct Pretend;

impl Pretend {
    fn monitors(&self, edit: impl FnMut(&mut Vec<Monitor>) + Send + 'static) {
        *pretend::MONITORS.lock().expect("monitores") = Some(Box::new(edit));
    }

    fn white(&self, white: f32) {
        *pretend::WHITE.lock().expect("branco") = Some(white);
    }
}

impl Drop for Pretend {
    fn drop(&mut self) {
        *pretend::MONITORS.lock().expect("monitores") = None;
        *pretend::WHITE.lock().expect("branco") = None;
    }
}

/// O monitor muda: o lugar novo é dito antes, e nenhuma imagem do antigo sai depois.
#[test]
fn o_monitor_muda_de_lugar() {
    let Some(_turn) = screen() else { return };
    let (item, area) = monitor();
    let canvas = Arc::new(Canvas::open("Ensaio do compartilhamento", area));
    canvas.show(1);
    let pretend = Pretend;
    let mut show = Show::of(item);
    assert_eq!(show.next(), Shared::Chosen(Some(area)));
    show.sharing.begin();
    show.wait_for(1);
    let moved = Some(Area {
        x: area.x - 500,
        ..area
    });
    // Outro número é outro monitor na mesma saída: a imagem segue, mas ninguém pode clicar nela.
    let steps = [
        (-500, 0, moved),
        (0, 0, Some(area)),
        (-500, 0, moved),
        (0, 1, None),
    ];
    for (n, (shift, other, expected)) in (2..).zip(steps) {
        let mut is_painted = false;
        pretend.monitors({
            let canvas = Arc::clone(&canvas);
            move |all| {
                // A tela muda bem na hora em que a captura nota o lugar novo. O que ela já tem é do antigo.
                if !std::mem::replace(&mut is_painted, true) {
                    canvas.show(n);
                    Canvas::settle();
                }
                all[0].area.x += shift;
                all[0].handle += other;
            }
        });
        assert_eq!(show.after_frames(), Shared::Chosen(expected));
        show.sharing.begin();
        let first = show.frame();
        assert!(first.key);
        assert_eq!(
            number(&show.open(&first)),
            Ok(n),
            "uma imagem do lugar antigo"
        );
    }
    pretend.monitors(Vec::clear);
    let end = show.after_frames();
    assert_eq!(end, Shared::Ended(End::SourceGone), "desligado");
}

/// A tela sai do HDR sem que nada mude nela: a captura troca de formato, e a imagem se acerta.
#[test]
fn a_tela_sai_do_hdr() {
    let Some(_turn) = screen() else { return };
    let canvas = Canvas::open("Ensaio do compartilhamento", PLACE);
    canvas.show(7);
    // Em um monitor comum o branco é 1. Com o dobro, a imagem sai escura.
    let hdr = Pretend;
    hdr.white(2.0);
    let mut show = Show::of(canvas.item());
    assert_eq!(show.next(), Shared::Chosen(None));
    show.sharing.begin();
    for _ in 0..3 {
        let frame = show.frame();
        assert!(number(&show.open(&frame)).is_err(), "sem o branco dito");
    }
    drop(hdr);
    assert!(!show.wait_for(7).key, "o vídeo não recomeça");
}

/// Uma captura que abre depois de mandarem parar se fecha sozinha.
#[test]
fn a_captura_que_abre_tarde_nao_fica() {
    let Some(_turn) = screen() else { return };
    let (item, area) = monitor();
    let canvas = Canvas::open("Ensaio do compartilhamento", area);
    canvas.show(5);
    let edge = || on_screen(area.x + 1, area.y + area.height as i32 / 2);
    eventually("cena na tela", || edge()[0] == edge()[1]);
    let before = edge();
    let gpu = Gpu::open().expect("placa");
    let line = Line::default();
    line.finish();
    line.stop();
    let source = Source::new(item).expect("aviso");
    let late = capture(&gpu, &source, &line, (area.width, area.height), false);
    assert_eq!(late.err(), Some(End::Cancelled));
    sleep(Duration::from_millis(300));
    assert_eq!(edge(), before, "sobrou a borda do sistema");
}

/// Sem quem veja, nada é capturado: a borda do sistema nem aparece.
#[test]
fn antes_da_vez_nada_e_capturado() {
    let Some(_turn) = screen() else { return };
    let (item, area) = monitor();
    let canvas = Canvas::open("Ensaio do compartilhamento", area);
    canvas.show(5);
    let edge = || on_screen(area.x + 1, area.y + area.height as i32 / 2);
    eventually("cena na tela", || edge()[0] == edge()[1]);
    let before = edge();
    let mut show = Show::of(item);
    assert!(matches!(show.next(), Shared::Chosen(_)));
    let until = Instant::now() + Duration::from_millis(700);
    while Instant::now() < until {
        assert_eq!(edge(), before, "a captura começou sem ninguém pedir");
        sleep(Duration::from_millis(5));
    }
    show.sharing.begin();
    show.wait_for(5);
    eventually("borda do sistema", || edge() != before);
    show.closer = None;
    eventually("fim da borda", || edge() == before);
    assert_eq!(show.next(), Shared::Ended(End::Cancelled));
}

/// Quem só assiste não mexe no mouse deste computador, e a tela se apagaria por falta de uso.
#[test]
fn a_tela_fica_acesa_enquanto_e_mostrada() {
    let Some(_turn) = screen() else { return };
    let is_kept_on = || {
        let mut state = EXECUTION_STATE::default();
        let (place, size) = ((&raw mut state).cast(), size_of_val(&state) as u32);
        // SAFETY: a chamada só escreve a resposta, do tamanho dito.
        let done =
            unsafe { CallNtPowerInformation(SystemExecutionState, None, 0, Some(place), size) };
        done.ok().expect("estado");
        state.contains(ES_DISPLAY_REQUIRED)
    };
    // Outro programa pode já pedir o mesmo.
    let before = is_kept_on();
    let canvas = Canvas::open("Ensaio do compartilhamento", PLACE);
    canvas.show(5);
    let mut show = Show::of(canvas.item());
    assert_eq!(show.next(), Shared::Chosen(None));
    assert_eq!(is_kept_on(), before, "ainda sem ninguém para ver");
    show.sharing.begin();
    show.wait_for(5);
    assert!(is_kept_on());
    show.closer = None;
    assert_eq!(is_kept_on(), before, "acabou");
}

/// Mesmo ciclo do programa, com escolha e captura na mesma thread e sem o seletor.
#[test]
fn a_janela_que_some_na_thread_do_seletor_encerra() {
    let Some(_turn) = screen() else { return };
    let canvas = Arc::new(Canvas::open("Ensaio do compartilhamento", PLACE));
    canvas.show(5);
    let selected = Arc::clone(&canvas);
    let mut show = Show::with(|outlet| {
        start(outlet, move |outlet, line| {
            let _com = crate::win::library::Apartment::enter().expect("apartamento");
            let item = selected.item();
            drop(selected);
            present(item, Gpu::open, outlet, line)
        })
    });
    assert_eq!(show.next(), Shared::Chosen(None));
    show.sharing.begin();
    show.wait_for(5);
    drop(canvas);
    assert_eq!(show.after_frames(), Shared::Ended(End::SourceGone));
}

#[test]
fn a_janela_que_some_encerra() {
    let Some(_turn) = screen() else { return };
    let canvas = Canvas::open("Ensaio do compartilhamento", PLACE);
    canvas.show(5);
    let mut show = Show::of(canvas.item());
    assert_eq!(show.next(), Shared::Chosen(None));
    show.sharing.begin();
    show.wait_for(5);
    let closing = Instant::now();
    drop(canvas);
    assert_eq!(show.after_frames(), Shared::Ended(End::SourceGone));
    report(format_args!(
        "a janela sumiu, e a imagem acabou em {:?}",
        closing.elapsed()
    ));
}

/// Uma placa que se pode arrancar: Direct3D 11 por cima do 12, que tem uma chamada para isso.
fn fragile() -> windows::core::Result<(Gpu, ID3D12Device5)> {
    // SAFETY: só cria objetos, com valores que vivem até o fim das chamadas.
    unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory1()?;
        let warp: IDXGIAdapter = factory.EnumWarpAdapter()?;
        let mut card: Option<ID3D12Device5> = None;
        D3D12CreateDevice(&warp, D3D_FEATURE_LEVEL_11_0, &mut card)?;
        let card = card.expect("placa");
        let queue: ID3D12CommandQueue =
            card.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default())?;
        let (mut device, mut context) = (None, None);
        D3D11On12CreateDevice(
            &card,
            D3D11_CREATE_DEVICE_BGRA_SUPPORT.0,
            None,
            Some(&[Some(queue.cast()?)]),
            0,
            Some(&mut device),
            Some(&mut context),
            None,
        )?;
        let gpu = Gpu::with(device.expect("placa"), context.expect("placa"))?;
        Ok((gpu, card))
    }
}

/// A placa cai com a tela parada, e nada falha: só perguntando se sabe.
#[test]
fn a_placa_que_cai_encerra() {
    let Some(_turn) = screen() else { return };
    let canvas = Canvas::open("Ensaio do compartilhamento", PLACE);
    canvas.show(5);
    let (gpu, card) = fragile().expect("placa");
    let item = canvas.item();
    let mut show = Show::with(|outlet| {
        start(outlet, move |outlet, line| {
            present(item, || Ok(gpu), outlet, line)
        })
    });
    assert_eq!(show.next(), Shared::Chosen(None));
    show.sharing.begin();
    show.wait_for(5);
    let falling = Instant::now();
    // SAFETY: arranca a placa deste ensaio, que ninguém mais usa.
    unsafe { card.RemoveDevice() };
    let mut after = 0;
    let end = loop {
        match show.next() {
            Shared::Frame(frame) => {
                assert_eq!(
                    number(&show.open(&frame)),
                    Ok(5),
                    "uma imagem que não era da tela"
                );
                after += 1;
                assert!(after < 40, "ninguém notou");
            }
            other => break other,
        }
    };
    assert_eq!(end, Shared::Ended(End::Failed));
    report(format_args!(
        "a placa caiu, e a imagem acabou em {:?}, depois de {after} quadros",
        falling.elapsed()
    ));
}

/// Encerrar fecha a captura na hora, mesmo que a thread dela esteja presa em outra coisa.
#[test]
fn encerrar_nao_espera_a_thread_ocupada() {
    let Some(_turn) = screen() else { return };
    let (item, area) = monitor();
    let canvas = Canvas::open("Ensaio do compartilhamento", area);
    canvas.show(5);
    let edge = move || on_screen(area.x + 1, area.y + area.height as i32 / 2);
    eventually("cena na tela", || edge()[0] == edge()[1]);
    let before = edge();
    let busy = Arc::new(AtomicBool::new(false));
    let show = Show::with({
        let busy = Arc::clone(&busy);
        move |outlet| {
            start(outlet, move |_, line| {
                let gpu = Gpu::open().expect("placa");
                let size = (area.width, area.height);
                let capture = Capture::open(&gpu, &item, size, false).expect("captura");
                assert!(line.captures(capture.handle()));
                busy.store(true, Ordering::Release);
                // Um codificador travado.
                sleep(Duration::from_millis(1_500));
                Ok(())
            })
        }
    });
    eventually("captura aberta", || {
        busy.load(Ordering::Acquire) && edge() != before
    });
    let Show {
        closer, sharing, ..
    } = show;
    let closing = Instant::now();
    let closing_thread = spawn(move || drop(closer));
    let border = eventually("fim da borda", || edge() == before);
    let ended = wait(sharing.next(true), Duration::from_secs(1));
    assert_eq!(ended, Some(Shared::Ended(End::Cancelled)));
    report(format_args!(
        "encerrar com a thread presa: a borda some em {border:?}"
    ));
    assert!(closing.elapsed() < Duration::from_millis(1_000));
    closing_thread.join().expect("fechar");
    let took = closing.elapsed();
    assert!(
        took < Duration::from_secs(3),
        "esperou só a thread: {took:?}"
    );
}

/// Uma falha inesperada na thread vira um fim, e quem encerra não fica esperando.
#[test]
fn uma_falha_na_thread_vira_fim() {
    let mut show = Show::with(|outlet| start(outlet, |_, _| panic!("de propósito")));
    assert_eq!(show.next(), Shared::Ended(End::Failed));
    let closing = Instant::now();
    show.closer = None;
    assert!(closing.elapsed() < Duration::from_secs(1));
}

#[test]
fn so_ha_h264() {
    assert!(crate::win::share::is_possible());
    // Em cargo test --lib isolado o auxiliar pode não ter sido construído.
    let installed = crate::win::process::program().is_some();
    assert_eq!(System.encodes(), crate::win::offer(installed));
    assert_eq!(System.decodes(), [Format::H264]);
    let show = Show::with(|outlet| System.share(Format::Vp8, outlet));
    assert_eq!(show.next(), Shared::Ended(End::Unsupported));
}

/// Os quadros saem inteiros, com o cabeçalho em cada quadro-chave, também pelo contrato.
#[test]
fn todo_quadro_chave_traz_o_cabecalho() {
    let Some(_turn) = screen() else { return };
    let canvas = Canvas::open("Ensaio do compartilhamento", PLACE);
    let mut show = Show::of(canvas.item());
    assert_eq!(show.next(), Shared::Chosen(None));
    show.sharing.begin();
    let mut keys = 0;
    for n in 1..20 {
        canvas.show(n);
        let frame = show.frame();
        show.open(&frame);
        assert_eq!(frame.key, annexb::header(&frame.bytes).is_some());
        keys += u32::from(frame.key);
        if n % 5 == 0 {
            show.sharing.refresh();
        }
    }
    assert!((3..=4).contains(&keys), "{keys}");
}
