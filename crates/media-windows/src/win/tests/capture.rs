//! A captura do sistema, de uma janela nossa e do monitor.

use kkvm_media::Area;
use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};

use super::canvas::{Canvas, Pointer, monitor};
use super::*;
use crate::win::capture::{Capture, News, Shot};
use crate::win::monitors;

const PLACE: Area = Area {
    x: 100,
    y: 100,
    width: 640,
    height: 360,
};
const SIZE: Size = (PLACE.width, PLACE.height);

fn next(capture: &Capture) -> Shot {
    let until = Instant::now() + Duration::from_secs(5);
    match capture.next(until).expect("captura viva") {
        News::Shot(shot) => shot,
        News::Nothing => panic!("nenhuma imagem em 5 s"),
        News::Gone => panic!("a janela sumiu"),
        News::Closed => panic!("a captura fechou"),
    }
}

/// O número da cena em uma imagem capturada.
fn read(gpu: &Gpu, shot: &Shot) -> Result<u32, String> {
    let plan = Plan {
        from: shot.size,
        texture: extent(&shot.texture),
        to: kkvm_media::fit(shot.size.0, shot.size.1, 1_920 * 1_080),
        white: None,
    };
    let mut converter = Converter::new(gpu, plan).expect("conversor");
    converter.draw(gpu, &shot.texture).expect("desenho");
    number(&seen(gpu, converter.image()))
}

/// Espera a captura mostrar a cena `wanted`.
fn wait_for(gpu: &Gpu, capture: &Capture, wanted: u32) -> Shot {
    let started = Instant::now();
    loop {
        let shot = next(capture);
        let seen = read(gpu, &shot);
        if seen == Ok(wanted) {
            return shot;
        }
        let late = started.elapsed() > Duration::from_secs(5);
        assert!(!late, "a cena {wanted} não apareceu: {seen:?}");
    }
}

/// Cor de um ponto da tela, como a pessoa a vê.
pub fn on_screen(x: i32, y: i32) -> [u8; 3] {
    // SAFETY: só lê um ponto da tela, e devolve o que pegou.
    let color = unsafe {
        let screen = GetDC(None);
        let color = GetPixel(screen, x, y);
        ReleaseDC(None, screen);
        color
    };
    [color.0 as u8, (color.0 >> 8) as u8, (color.0 >> 16) as u8]
}

#[test]
fn a_imagem_e_a_mais_nova_e_diz_quando_foi() {
    let Some(_turn) = screen() else { return };
    let gpu = Gpu::open().expect("placa");
    let canvas = Canvas::open("Ensaio da captura", PLACE);
    canvas.show(1);
    let item = canvas.item();
    assert_eq!(monitors::size(&item).expect("tamanho"), SIZE);
    let opened = Instant::now();
    let capture = Capture::open(&gpu, &item, SIZE, false).expect("captura");
    let first = next(&capture);
    report(format_args!(
        "captura: primeira imagem em {:?}",
        opened.elapsed()
    ));
    assert_eq!((first.size, first.content), (SIZE, SIZE));
    drop(first);
    for n in 2..30 {
        let painted = Instant::now();
        canvas.show(n);
        let shot = wait_for(&gpu, &capture, n);
        assert!(shot.at <= Instant::now());
        // A hora é a da imagem, e não a de quando alguém a buscou.
        let age = shot.at.saturating_duration_since(painted);
        assert!(age < Duration::from_secs(1), "{age:?}");
    }
    // Várias mudanças sem ninguém olhar: só a última interessa.
    for n in 30..40 {
        canvas.show(n);
        sleep(Duration::from_millis(30));
    }
    sleep(Duration::from_millis(100));
    assert_eq!(read(&gpu, &next(&capture)), Ok(39));
    // E nada mais, enquanto a janela não muda.
    let news = capture.next(Instant::now() + Duration::from_millis(300));
    assert!(matches!(news, Ok(News::Nothing)));
}

/// Quem encerra não espera a captura, e quem espera uma imagem sabe na hora.
#[test]
fn fechar_acorda_quem_espera() {
    let Some(_turn) = screen() else { return };
    let gpu = Gpu::open().expect("placa");
    let canvas = Canvas::open("Ensaio da captura", PLACE);
    let capture = Capture::open(&gpu, &canvas.item(), SIZE, false).expect("captura");
    next(&capture);
    let handle = capture.handle();
    let closer = spawn(move || {
        sleep(Duration::from_millis(100));
        let started = Instant::now();
        handle.close();
        (started, started.elapsed())
    });
    let news = capture.next(Instant::now() + Duration::from_secs(5));
    let woken = Instant::now();
    assert!(matches!(news, Ok(News::Closed)));
    let (closed, took) = closer.join().expect("fechar");
    report(format_args!(
        "captura: fechar levou {took:?}, e quem esperava soube em {:?}",
        woken.duration_since(closed)
    ));
    canvas.show(5);
    let news = capture.next(Instant::now() + Duration::from_millis(100));
    assert!(matches!(news, Ok(News::Closed)), "nada vem depois");
}

#[test]
fn a_janela_que_some_acaba_com_a_captura() {
    let Some(_turn) = screen() else { return };
    let gpu = Gpu::open().expect("placa");
    let canvas = Canvas::open("Ensaio da captura", PLACE);
    let capture = Capture::open(&gpu, &canvas.item(), SIZE, false).expect("captura");
    next(&capture);
    let closed = Instant::now();
    drop(canvas);
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        match capture.next(until).expect("captura viva") {
            News::Gone => break,
            News::Nothing => panic!("ninguém avisou que a janela sumiu"),
            _ => {}
        }
    }
    report(format_args!(
        "captura: a janela sumiu, e soube em {:?}",
        closed.elapsed()
    ));
}

/// A janela muda de tamanho: a imagem diz o tamanho novo, e depois de pedir outro tamanho vem inteira.
#[test]
fn a_janela_muda_de_tamanho() {
    let Some(_turn) = screen() else { return };
    let gpu = Gpu::open().expect("placa");
    let canvas = Canvas::open("Ensaio da captura", PLACE);
    canvas.show(3);
    let mut capture = Capture::open(&gpu, &canvas.item(), SIZE, false).expect("captura");
    next(&capture);
    for (n, (width, height)) in (4..).zip([(800, 450), (400, 300), (1280, 720), (333, 222)]) {
        canvas.place(Area {
            width,
            height,
            ..PLACE
        });
        canvas.show(n);
        let new = (width, height);
        let mut waited = 0;
        while next(&capture).content != new {
            waited += 1;
            assert!(waited < 100, "o tamanho novo não apareceu");
        }
        capture.renew(new, false).expect("tamanho novo");
        let shot = wait_for(&gpu, &capture, n);
        assert_eq!((shot.size, shot.content), (new, new));
        assert_eq!(extent(&shot.texture), new);
    }
}

/// Recomeçar joga fora o que já foi capturado e dá outra imagem, mesmo com tudo parado.
#[test]
fn recomecar_da_uma_imagem_nova() {
    let Some(_turn) = screen() else { return };
    let gpu = Gpu::open().expect("placa");
    let canvas = Canvas::open("Ensaio da captura", PLACE);
    canvas.show(8);
    let mut capture = Capture::open(&gpu, &canvas.item(), SIZE, false).expect("captura");
    // Com uma imagem na mão, como na vida real.
    let mut held = wait_for(&gpu, &capture, 8);
    for _ in 0..20 {
        let before = Instant::now();
        capture.renew(SIZE, false).expect("recomeço");
        let shot = next(&capture);
        assert!(shot.at >= before, "uma imagem de antes não serve");
        assert_eq!(read(&gpu, &shot), Ok(8));
        held = shot;
    }
    drop(held);
}

/// O monitor inteiro, com o ponteiro desenhado e a borda do sistema enquanto dura.
#[test]
fn o_monitor_tem_ponteiro_e_borda() {
    let Some(_turn) = screen() else { return };
    let gpu = Gpu::open().expect("placa");
    let (item, area) = monitor();
    let size = (area.width, area.height);
    let canvas = Canvas::open("Ensaio da captura", area);
    canvas.show(21);
    let away = Pointer::at(
        area.x + area.width as i32 - 1,
        area.y + area.height as i32 / 3,
    );
    let edge = || on_screen(area.x + 1, area.y + area.height as i32 / 2);
    eventually("cena na tela", || edge()[0] == edge()[1]);
    let plain_edge = edge();
    assert_eq!(monitors::size(&item).expect("tamanho"), size);
    let capture = Capture::open(&gpu, &item, size, false).expect("captura");
    wait_for(&gpu, &capture, 21);
    let shown = eventually("borda do sistema", || edge() != plain_edge);
    report(format_args!(
        "borda: aparece em {shown:?}, da cor {:?}",
        edge()
    ));

    // No meio de um quadrado cinza, só o ponteiro muda a imagem.
    let (x, y) = (
        area.x + area.width as i32 / 2,
        area.y + area.height as i32 * 13 / 18,
    );
    let gray = |shot: &Shot| {
        let mut converter = Converter::new(&gpu, plain(size)).expect("conversor");
        converter.draw(&gpu, &shot.texture).expect("desenho");
        let picture = seen(&gpu, converter.image());
        let (left, top) = ((x - area.x) as u32, (y - area.y) as u32);
        let around = (0..24).flat_map(|dx| (0..24).map(move |dy| (left + dx, top + dy)));
        around
            .filter(|(x, y)| picture.rgb(*x, *y)[0].abs_diff(128) > 40)
            .count()
    };
    canvas.show(23);
    assert_eq!(gray(&wait_for(&gpu, &capture, 23)), 0);
    Pointer::put(x, y);
    let started = Instant::now();
    let pixels = loop {
        let pixels = gray(&next(&capture));
        if pixels > 0 {
            break pixels;
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "ponteiro na imagem"
        );
    };
    report(format_args!("ponteiro: {pixels} pontos na imagem"));

    let closing = Instant::now();
    capture.handle().close();
    eventually("fim da borda", || edge() == plain_edge);
    report(format_args!("borda: some em {:?}", closing.elapsed()));
    drop(away);
}

/// Uma janela que se protege de capturas sai preta, como o sistema manda.
#[test]
fn conteudo_protegido_nao_aparece() {
    let Some(_turn) = screen() else { return };
    let gpu = Gpu::open().expect("placa");
    let (item, area) = monitor();
    let size = (area.width, area.height);
    let canvas = Canvas::open("Ensaio da captura", area);
    canvas.show(33);
    let capture = Capture::open(&gpu, &item, size, false).expect("captura");
    wait_for(&gpu, &capture, 33);
    canvas.protect();
    let mut converter = Converter::new(&gpu, plain(size)).expect("conversor");
    let started = Instant::now();
    loop {
        converter
            .draw(&gpu, &next(&capture).texture)
            .expect("desenho");
        let picture = seen(&gpu, converter.image());
        let middle = picture.rgb(size.0 / 2, size.1 / 4);
        if middle.iter().all(|value| *value < 8) {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(5), "{middle:?}");
    }
}
