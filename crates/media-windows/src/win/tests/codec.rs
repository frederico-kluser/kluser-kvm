//! Comprimir e abrir, com o codificador e o decodificador que este Windows escolhe.

use kkvm_lab::scene::Clip;
use kkvm_media::Quality;

use super::*;
use crate::annexb;
use crate::bits::Writer;
use crate::proof;
use crate::sps::Sps;
use crate::win::decoder::Decoder;
use crate::win::encoder::Compressor;
use crate::win::watch::Eyes;

const SMALL: Size = (640, 360);

/// Tudo o que transforma cenas em quadros.
pub struct Press {
    pub gpu: Gpu,
    converter: Converter,
    compressor: Compressor,
    quality: Quality,
}

impl Press {
    pub fn new(size: Size, quality: Quality) -> Self {
        let gpu = Gpu::open().expect("placa");
        Self {
            converter: Converter::new(&gpu, plain(size)).expect("conversor"),
            compressor: Compressor::default(),
            quality,
            gpu,
        }
    }

    /// Quem comprimiu o último quadro.
    pub fn name(&self) -> String {
        self.compressor.encoder().expect("codificador").name()
    }

    /// Comprime uma imagem da tela. Diz quanto levou para converter e para comprimir.
    pub fn timed(&mut self, screen: &ID3D11Texture2D, key: bool) -> (Duration, Duration, Vec<u8>) {
        let started = Instant::now();
        self.converter.draw(&self.gpu, screen).expect("desenho");
        // Sem isto a placa só desenharia depois, e o tempo cairia na conta do codificador.
        self.gpu.finish();
        let drawn = started.elapsed();
        let (_, frame) = self.press(key);
        (drawn, started.elapsed() - drawn, frame)
    }

    /// Comprime a cena `number`.
    pub fn frame(&mut self, number: u32, key: bool) -> (bool, Vec<u8>) {
        let screen = screenshot(&self.gpu, self.converter.plan.to, number);
        self.converter.draw(&self.gpu, &screen).expect("desenho");
        self.press(key)
    }

    fn press(&mut self, key: bool) -> (bool, Vec<u8>) {
        let image = self.converter.image();
        self.compressor
            .press(&self.gpu, image, self.quality, key)
            .expect("quadro")
    }
}

/// O decodificador do processador, e o da placa se houver um.
pub fn decoders() -> Vec<Decoder> {
    let card = Gpu::open().ok().filter(|gpu| !gpu.is_software);
    let hardware = card.and_then(|gpu| Decoder::hardware(gpu).ok());
    let software = Decoder::software().expect("decodificador");
    [Some(software), hardware].into_iter().flatten().collect()
}

/// Cenas de 1 em diante, com as de `keys` pedidas como quadro-chave.
fn clip(size: Size, count: u32, keys: &[u32]) -> Vec<Vec<u8>> {
    let mut press = Press::new(size, Quality::FULL);
    (1..=count)
        .map(|n| press.frame(n, keys.contains(&n)).1)
        .collect()
}

/// O número na imagem de um quadro, se ele abre.
fn open(decoder: &mut Decoder, bytes: &[u8]) -> Option<Result<u32, String>> {
    let picture = decoder.open(bytes).expect("decodificador vivo")?;
    Some(number(&picture))
}

/// Cada imagem vira um quadro na hora, e cada quadro vira a imagem dele sem esperar o seguinte.
#[test]
fn um_entra_um_sai() {
    for size in [SMALL, (1280, 720)] {
        let mut press = Press::new(size, Quality::FULL);
        let mut decoders = decoders();
        for n in 1..=40 {
            let key = n == 1 || n == 25;
            let (alone, bytes) = press.frame(n, key);
            assert_eq!(alone, key, "quadro {n}");
            check_shape(&bytes, key, size);
            for decoder in &mut decoders {
                let picture = decoder.open(&bytes).expect("vivo").expect("abre na hora");
                assert_eq!((picture.width, picture.height), size);
                assert_eq!(picture.colors, VIDEO);
                assert_eq!(number(&picture), Ok(n));
            }
        }
        report(format_args!(
            "{size:?}: comprime {}; abre na placa: {:?}",
            press.name(),
            decoders
                .iter()
                .map(Decoder::is_hardware)
                .collect::<Vec<_>>()
        ));
    }
}

/// O formato combinado: só fatias, com SPS e PPS antes de cada quadro-chave, e o que o SPS promete.
fn check_shape(bytes: &[u8], key: bool, size: Size) {
    let kinds: Vec<u8> = annexb::units(bytes).map(|unit| unit[0] & 31).collect();
    assert!(bytes.starts_with(&[0, 0, 0, 1]));
    match key {
        true => {
            assert_eq!(kinds[..2], [7, 8]);
            assert!(kinds.len() > 2 && kinds[2..].iter().all(|kind| *kind == 5));
            let sps = Sps::parse(annexb::header(bytes).expect("SPS")).expect("SPS legível");
            assert_eq!((sps.width, sps.height), size);
            assert_eq!(sps.profile, 100, "High");
            assert!(sps.level <= 42, "nível {}", sps.level);
            assert_eq!(sps.reorder, Some(0));
            assert_eq!(sps.colors(), VIDEO);
        }
        false => assert!(!kinds.is_empty() && kinds.iter().all(|kind| *kind == 1)),
    }
}

/// Cada quadro que se decodifica sozinho custa muitos bits. Em um minuto de vídeo, só vem o que foi pedido.
#[test]
fn nenhum_quadro_chave_sem_pedido() {
    let mut press = Press::new((64, 64), Quality::FULL);
    for n in 1..=3_600 {
        assert_eq!(press.frame(n % 100, n == 1).0, n == 1, "quadro {n}");
    }
}

/// Todos os tamanhos que [`crate::size::frame`] pode pedir, das janelas minúsculas às telas largas e em pé.
#[test]
fn todo_tamanho_abre() {
    let gpu = Gpu::open().expect("placa");
    let sizes = [
        (64, 64),
        (66, 98),
        (64, 1080),
        (1920, 64),
        (176, 144),
        (1366, 768),
        (1080, 1920),
        (1920, 1080),
        (2714, 762),
        (4096, 506),
        (506, 4096),
        (4096, 64),
    ];
    for size in sizes {
        assert_eq!(crate::size::frame(size, Quality::FULL.pixels), size);
        let encoder = Compressor::default().open(&gpu, size, Quality::FULL);
        let proven = encoder.and_then(|mut encoder| encoder.prove(&gpu));
        proven.unwrap_or_else(|e| panic!("{size:?}: {e}"));
    }
}

/// A rede piorou: os quadros encolhem sem recomeçar o vídeo.
#[test]
fn a_taxa_muda_sem_quadro_chave() {
    let quality = Quality {
        bitrate: 8_000_000,
        rate: 30,
        ..Quality::FULL
    };
    let mut press = Press::new(SMALL, quality);
    let area = (SMALL.0 * SMALL.1) as usize;
    let mut seed = 1_u32;
    let mut second = |bitrate, first| {
        let quality = Quality { bitrate, ..quality };
        let mut sizes = Vec::new();
        for n in 0..30 {
            // Ruído, que não se comprime: o tamanho é o que a taxa deixa.
            let mut bytes = vec![128; area * 3 / 2];
            for byte in &mut bytes[..area] {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *byte = 16 + (seed >> 24) as u8 % 200;
            }
            let image = press.gpu.filled(SMALL, &bytes).expect("textura");
            let (alone, frame) = press
                .compressor
                .press(&press.gpu, &image, quality, first && n == 0)
                .expect("quadro");
            assert_eq!(alone, first && n == 0, "quadro {n} em {bitrate}");
            sizes.push(frame.len() * 8);
            sleep(Duration::from_millis(33));
        }
        sizes[10..].iter().sum::<usize>() * 30 / 20
    };
    let (high, low) = (second(8_000_000, true), second(1_000_000, false));
    report(format_args!(
        "8 Mb/s viram {high} b/s; 1 Mb/s vira {low} b/s"
    ));
    assert!(low * 3 < high, "{low} e {high}");
}

/// O que não se entende não vira imagem, e o próximo que se decodifica sozinho recomeça.
#[test]
fn o_que_nao_abre_nao_mostra_nada() {
    let frames = clip(SMALL, 9, &[1, 7]);
    let half = |frame: &[u8]| frame[..frame.len() / 2].to_vec();
    let noisy = |frame: &[u8]| {
        let mut frame = frame.to_vec();
        let from = frame.len() / 3;
        frame[from..]
            .iter_mut()
            .step_by(7)
            .for_each(|byte| *byte ^= 0x55);
        frame
    };
    let headless: Vec<u8> = {
        let slices = annexb::units(&frames[6]).filter(|unit| unit[0] & 31 == 5);
        slices
            .flat_map(|unit| [&[0, 0, 0, 1], unit].concat())
            .collect()
    };
    let cases = [
        ("vazio", Vec::new()),
        ("lixo", (0..2_000_u32).map(|n| (n * 31 / 8) as u8).collect()),
        ("só códigos de início", vec![0, 0, 0, 1, 0, 0, 0, 1]),
        ("cortado", half(&frames[1])),
        ("com ruído", noisy(&frames[1])),
        ("SPS ilegível", vec![0, 0, 0, 1, 0x67, 0x64]),
        ("grande demais", too_large()),
    ];
    for (what, bytes) in cases {
        let mut decoder = Decoder::software().expect("decodificador");
        assert_eq!(open(&mut decoder, &frames[0]), Some(Ok(1)));
        assert_eq!(open(&mut decoder, &bytes), None, "{what}");
        for n in [7, 8, 9] {
            let seen = open(&mut decoder, &frames[n as usize - 1]);
            assert_eq!(seen, Some(Ok(n)), "depois de {what}");
        }
    }
    // Sem nada antes, só um quadro com cabeçalho serve.
    let mut decoder = Decoder::software().expect("decodificador");
    for bytes in [&frames[1], &frames[2], &headless] {
        assert_eq!(open(&mut decoder, bytes), None);
    }
    assert_eq!(open(&mut decoder, &frames[6]), Some(Ok(7)));
}

/// Um cabeçalho que pede um quadro de 16384 × 16384.
fn too_large() -> Vec<u8> {
    let mut sps = Writer::default();
    [66, 0, 62].into_iter().for_each(|byte| sps.bits(byte, 8));
    // Número do SPS, contagem de quadros, ordem de saída, referências.
    [0, 0, 2, 1]
        .into_iter()
        .for_each(|number| sps.number(number));
    sps.flag(false);
    [1_023, 1_023].into_iter().for_each(|side| sps.number(side));
    // Quadros inteiros, sem recorte nem cores.
    [true, true, false, false]
        .into_iter()
        .for_each(|flag| sps.flag(flag));
    let unit = [&[0x67], &sps.finish()[..]].concat();
    assert_eq!(Sps::parse(&unit).expect("legível").width, 16_384);
    [&[0, 0, 0, 1], &unit[..], &[0, 0, 0, 1, 0x65, 0x88, 0x84]].concat()
}

/// Quem assiste pode segurar imagens: as seguintes não escrevem em cima.
#[test]
fn imagens_guardadas_continuam_inteiras() {
    let frames = clip(SMALL, 12, &[1]);
    let mut decoder = Decoder::software().expect("decodificador");
    let kept: Vec<Picture> = frames
        .iter()
        .map(|bytes| decoder.open(bytes).expect("vivo").expect("abre"))
        .collect();
    // Também depois de o decodificador sumir.
    drop(decoder);
    for (n, picture) in (1..).zip(&kept) {
        assert_eq!(number(picture), Ok(n));
    }
}

#[test]
fn o_conversor_devolve_a_textura_da_captura() {
    let gpu = Gpu::open().expect("placa");
    let mut converter = Converter::new(&gpu, plain(SMALL)).expect("conversor");
    converter
        .draw(&gpu, &screenshot(&gpu, SMALL, 1))
        .expect("desenho");
    let mut source = [None];
    // SAFETY: lê o único recurso usado pelo conversor e solta a referência ao sair.
    unsafe { gpu.context.PSGetShaderResources(0, Some(&mut source)) };
    assert!(source[0].is_none(), "a placa reteve a textura da captura");
}

#[test]
fn o_lugar_volta_so_depois_da_ultima_imagem() {
    let mut decoder = Decoder::software().expect("decodificador");
    let frame = &clip(SMALL, 1, &[1])[0];
    let picture = decoder.open(frame).expect("vivo").expect("imagem");
    let kept = picture.clone();
    drop(picture);
    assert_eq!(decoder.spares(), 0);
    drop(kept);
    assert_eq!(decoder.spares(), 1);
}

/// O tamanho muda no meio, e a imagem muda com ele no mesmo quadro.
#[test]
fn o_tamanho_muda_no_meio() {
    let mut decoder = Decoder::software().expect("decodificador");
    for (first, size) in [(1, SMALL), (4, (1280, 720)), (7, (1920, 1080)), (10, SMALL)] {
        let mut press = Press::new(size, Quality::FULL);
        for n in first..first + 3 {
            let (_, bytes) = press.frame(n, n == first);
            let picture = decoder.open(&bytes).expect("vivo").expect("abre na hora");
            assert_eq!((picture.width, picture.height), size);
            assert_eq!(number(&picture), Ok(n));
        }
    }
}

/// A placa só abre quadros sozinha depois de provar que abre igual ao processador.
#[test]
fn a_placa_precisa_concordar_com_o_processador() {
    let frames = clip(SMALL, 9, &[1]);
    let software = || Decoder::software().expect("decodificador");
    let see = |eyes: &mut Eyes, bytes: &[u8]| eyes.look(bytes).map(|picture| number(&picture));
    let mut eyes = Eyes::new(software(), Some(software()));
    for (n, bytes) in (1..).zip(&frames) {
        assert_eq!(see(&mut eyes, bytes), Some(Ok(n)));
        assert_eq!(eyes.is_checking(), n < 4, "quadro {n}");
    }
    // Uma que não abre igual sai de cena, sem que se veja nada errado. Esta já ouviu um quadro a mais, e erra os
    // que dependem do anterior.
    let mut lost = software();
    for bytes in [&frames[0], &frames[1], &frames[2]] {
        lost.open(bytes).expect("vivo");
    }
    let mut eyes = Eyes::new(lost, Some(software()));
    // O processador ainda não viu nenhum: os dois só concordam depois do quadro 1.
    assert_eq!(see(&mut eyes, &frames[3]), None);
    assert!(!eyes.is_checking(), "ficou só o processador");
    for (n, bytes) in (1..).zip(&frames) {
        assert_eq!(see(&mut eyes, bytes), Some(Ok(n)));
    }
}

/// Um decodificador por software pode aceitar a primeira chave sem devolver a imagem.
#[test]
fn um_decodificador_mudo_na_primeira_chave_da_lugar_a_outro() {
    let frames = clip(SMALL, 2, &[1]);
    let mut eyes = Eyes::new(Decoder::software().expect("decodificador"), None);
    let first = eyes.accept(&frames[0], Ok(None)).expect("primeira imagem");
    assert_eq!(number(&first), Ok(1));
    let second = eyes.look(&frames[1]).expect("imagem dependente");
    assert_eq!(number(&second), Ok(2));
}

/// O decodificador morre no meio: outro assume, e a imagem volta no próximo quadro que se decodifica sozinho.
#[test]
fn um_decodificador_que_morre_da_lugar_a_outro() {
    let frames = clip(SMALL, 9, &[1, 4, 7]);
    let mut eyes = Eyes::new(Decoder::software().expect("decodificador"), None);
    let see = |eyes: &mut Eyes, n: usize| eyes.look(&frames[n - 1]).map(|p| number(&p));
    assert_eq!(see(&mut eyes, 1), Some(Ok(1)));
    eyes.hurt();
    assert_eq!(see(&mut eyes, 2), None);
    assert_eq!(see(&mut eyes, 3), None);
    assert_eq!(see(&mut eyes, 4), Some(Ok(4)));
    assert_eq!(see(&mut eyes, 5), Some(Ok(5)));
    // Se morre bem em um desses, nem ele se perde.
    eyes.hurt();
    for n in 7..=9 {
        assert_eq!(see(&mut eyes, n as usize), Some(Ok(n)));
    }
}

/// Grava a amostra que os outros sistemas abrem. O registro leva os bytes, para quem a guarda no repositório.
#[test]
#[ignore = "só para renovar fixtures/video/windows.h264"]
fn gravar_a_amostra() {
    let quality = Quality {
        bitrate: 4_000_000,
        rate: 30,
        ..Quality::FULL
    };
    let mut press = Press::new(SMALL, quality);
    // O 7 é pedido no meio, como quando um quadro se perde.
    let clip = Clip((1..=12).map(|n| press.frame(n, n == 1 || n == 7)).collect());
    report(format_args!("amostra de {}", press.name()));
    for part in clip.to_bytes().chunks(400) {
        let hex: String = part.iter().map(|byte| format!("{byte:02x}")).collect();
        report(format_args!("amostra {hex}"));
    }
}

/// O quadro de ensaio passa pelo codificador e pelo decodificador deste Windows.
#[test]
fn a_prova_da_placa_aceita_um_codificador_bom() {
    let mut press = Press::new(SMALL, Quality::FULL);
    let encoder = Compressor::default().open(&press.gpu, SMALL, Quality::FULL);
    encoder
        .expect("codificador")
        .prove(&press.gpu)
        .expect("prova");
    // E não aceita a imagem errada.
    let (_, bytes) = press.frame(1, true);
    let mut decoder = Decoder::software().expect("decodificador");
    let picture = decoder.open(&bytes).expect("vivo").expect("abre");
    assert!(!proof::shows(&picture, 1));
}
