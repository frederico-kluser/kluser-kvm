//! A captura do sistema, de uma janela nossa e do monitor.

use kkvm_media::Area;
use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_MINIMIZE, SW_SHOWNORMAL};

use super::canvas::{Canvas, Pointer, monitor};
use super::*;
use crate::win::capture::{Capture, News, Shot, Source};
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
    assert_eq!(monitors::size(&item), Some(SIZE));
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
    // Várias mudanças sem ninguém olhar: só a última interessa. Uma máquina ocupada pode entregar a penúltima antes.
    for n in 30..40 {
        canvas.show(n);
        sleep(Duration::from_millis(30));
    }
    sleep(Duration::from_millis(100));
    let mut seen = vec![read(&gpu, &next(&capture))];
    while seen.last() != Some(&Ok(39)) {
        seen.push(read(&gpu, &next(&capture)));
    }
    assert!(seen.len() <= 2, "acumulou: {seen:?}");
    // E nada mais, enquanto a janela não muda.
    eventually("silêncio", || {
        let news = capture.next(Instant::now() + Duration::from_millis(300));
        matches!(news, Ok(News::Nothing))
    });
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

/// Uma janela fechada é notada sem que ninguém avise. Uma minimizada ou escondida ainda existe.
#[test]
fn a_janela_que_some_e_notada() {
    let Some(_turn) = screen() else { return };
    let gpu = Gpu::open().expect("placa");
    let canvas = Canvas::open("Ensaio da captura", PLACE);
    canvas.show(4);
    report(format_args!("janelas criadas: 1"));
    let source = Source::new(canvas.item()).expect("aviso");
    let capture = Capture::open(&gpu, &source.item, SIZE, false).expect("captura");
    wait_for(&gpu, &capture, 4);
    assert!(!source.is_gone());
    report(format_args!("capturas abertas: 1"));
    for (index, how) in [SW_MINIMIZE, SW_HIDE].into_iter().enumerate() {
        canvas.change(how);
        report(format_args!("mudanças de estado: {}", index + 1));
        sleep(Duration::from_millis(500));
        assert!(!source.is_gone(), "{how:?}");
        canvas.change(SW_SHOWNORMAL);
        canvas.show(5);
        wait_for(&gpu, &capture, 5);
        report(format_args!("janelas restauradas: {}", index + 1));
        canvas.show(4);
    }
    // A janela responde à mesma thread que terminou de pintá-la antes de ser destruída.
    Canvas::settle();
    report(format_args!("pedidos de fechamento: 1"));
    drop(canvas);
    report(format_args!("janelas destruídas: 1"));
    let took = eventually("fim da janela", || source.is_gone());
    report(format_args!("captura: a janela sumiu, e soube em {took:?}"));
    drop(capture);
    report(format_args!("capturas encerradas: 1"));
}

/// A janela muda de tamanho: a imagem diz o tamanho novo, e vem cortada só se não cabe.
#[test]
fn a_janela_muda_de_tamanho() {
    let Some(_turn) = screen() else { return };
    let gpu = Gpu::open().expect("placa");
    let canvas = Canvas::open("Ensaio da captura", PLACE);
    canvas.show(3);
    let item = canvas.item();
    let capture = Capture::open(&gpu, &item, SIZE, false).expect("captura");
    next(&capture);
    for (n, (width, height)) in (4..).zip([(800, 450), (400, 300), (900, 200), (333, 222)]) {
        canvas.place(Area {
            width,
            height,
            ..PLACE
        });
        canvas.show(n);
        let new = (width, height);
        let mut waited = 0;
        let shot = loop {
            let shot = next(&capture);
            if shot.content == new {
                break shot;
            }
            waited += 1;
            assert!(waited < 100, "o tamanho novo não apareceu");
        };
        assert_eq!(shot.size, (width.min(SIZE.0), height.min(SIZE.1)));
        drop(shot);
        if width <= SIZE.0 && height <= SIZE.1 {
            canvas.show(n + 10);
            wait_for(&gpu, &capture, n + 10);
        }
        // Em outra captura, com lugar de sobra, ela vem inteira.
        let larger = Capture::open(&gpu, &item, (1024, 768), false).expect("captura");
        canvas.show(n + 20);
        let shot = wait_for(&gpu, &larger, n + 20);
        assert_eq!((shot.size, shot.content), (new, new));
    }
}

/// Outra captura do mesmo item dá uma imagem mesmo com tudo parado, e fechar a primeira não a atrapalha.
#[test]
fn uma_captura_da_lugar_a_outra() {
    let Some(_turn) = screen() else { return };
    let gpu = Gpu::open().expect("placa");
    let canvas = Canvas::open("Ensaio da captura", PLACE);
    canvas.show(8);
    let item = canvas.item();
    let mut capture = Capture::open(&gpu, &item, SIZE, false).expect("captura");
    // Com uma imagem na mão, como na vida real.
    let mut held = wait_for(&gpu, &capture, 8);
    for n in 9..20 {
        let opening = Instant::now();
        capture = Capture::open(&gpu, &item, SIZE, false).expect("captura");
        let shot = next(&capture);
        let took = opening.elapsed();
        assert_eq!(read(&gpu, &shot), Ok(n - 1), "a que já estava à vista");
        // A imagem da captura fechada continua inteira.
        assert_eq!(read(&gpu, &held), Ok(n - 1));
        assert!(took < Duration::from_secs(1), "{took:?}");
        canvas.show(n);
        held = wait_for(&gpu, &capture, n);
    }
}

/// Com a luz linear, como em uma tela em HDR, a cena é a mesma.
#[test]
fn a_luz_linear_da_a_mesma_cena() {
    let Some(_turn) = screen() else { return };
    let gpu = Gpu::open().expect("placa");
    let canvas = Canvas::open("Ensaio da captura", PLACE);
    canvas.show(1);
    let capture = Capture::open(&gpu, &canvas.item(), SIZE, true).expect("captura");
    for n in 1..6 {
        canvas.show(n);
        let started = Instant::now();
        loop {
            let shot = next(&capture);
            assert!(shot.is_hdr);
            let plan = Plan {
                white: Some(1.0),
                ..plain(SIZE)
            };
            let mut converter = Converter::new(&gpu, plan).expect("conversor");
            converter.draw(&gpu, &shot.texture).expect("desenho");
            let seen = number(&seen(&gpu, converter.image()));
            if seen == Ok(n) {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(5), "{seen:?}");
        }
    }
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
    assert_eq!(monitors::size(&item), Some(size));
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

/// Também no pipe do auxiliar, o tempo em trânsito conta para a idade.
#[test]
fn o_instante_do_quadro_desconta_a_espera() {
    let at = crate::win::capture::now();
    sleep(Duration::from_millis(50));
    let captured = crate::win::capture::instant(at);
    assert!(captured.elapsed() >= Duration::from_millis(40));
}
