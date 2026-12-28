//! As amostras de `fixtures/video`, feitas por cada sistema, abertas pelo decodificador deste.

#![cfg(windows)]

use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use kkvm_lab::scene::{read, samples};
use kkvm_media::{Coded, Format, Watching};

/// Um quadro entra, uma imagem sai: cada quadro só é entregue depois de a imagem do anterior aparecer, e ela é a
/// dele. O motor conta com isso para saber se um clique na imagem ainda vale.
#[test]
fn cada_quadro_das_amostras_abre_assim_que_entra() {
    for (path, clip) in samples() {
        let name = path.display();
        let (notify, news) = channel();
        let (watching, reel) = Watching::new(move || {
            let _ = notify.send(());
        });
        let screen = watching.screen();
        kkvm_media_windows::studio().watch(Format::H264, reel);
        for (n, (key, bytes)) in (1..).zip(clip.0) {
            let at = Instant::now();
            let bytes = bytes.into();
            watching.push(Coded { key, at, bytes }, n * 1_500, true);
            let waited = news.recv_timeout(Duration::from_secs(10));
            waited.unwrap_or_else(|_| panic!("{name}: o quadro {n} não abriu sozinho"));
            let (count, picture) = screen.latest().expect("imagem");
            assert_eq!(count, u64::from(n), "{name}: uma imagem por quadro");
            let seen = read((picture.width, picture.height), |x, y| picture.rgb(x, y));
            assert_eq!(seen, Ok(n), "{name}: quadro {n}");
        }
    }
}
