//! Da janela ao GStreamer pelo mesmo processo que é instalado. Não usa tela nem compositor.
#![cfg(target_os = "linux")]

use kkvm_lab::scene::{Clip, read};
use kkvm_media::{Coded, Format, Studio, Watching};
use kkvm_media_linux::{Linux, Setup};
use std::process::Stdio;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

fn studio() -> Linux {
    Linux::new(Setup {
        program: env!("CARGO_BIN_EXE_kluser-kvm-imagem").into(),
        vars: vec![(
            "DBUS_SESSION_BUS_ADDRESS".into(),
            "unix:path=/inexistente".into(),
        )],
        log: Stdio::inherit,
    })
}

#[test]
fn sondar_nao_depende_de_sessao_grafica() {
    let studio = studio();
    assert_eq!(studio.missing(), None);
    for format in [Format::H264, Format::Vp8] {
        assert!(studio.encodes().contains(&format));
        assert!(studio.decodes().contains(&format));
    }
}

#[test]
fn cada_amostra_abre_sem_esperar_pelo_quadro_seguinte() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/video");
    let mut count = 0;
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|kind| kind != "h264") {
            continue;
        }
        let clip = Clip::from_bytes(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(clip.0.len(), 12);
        let (notify, news) = channel();
        let (watching, reel) = Watching::new(move || {
            let _ = notify.send(());
        });
        let screen = watching.screen();
        studio().watch(Format::H264, reel);
        let mut kept = Vec::new();
        for (n, (key, bytes)) in (1..).zip(clip.0) {
            let frame = Coded {
                key,
                at: Instant::now(),
                bytes: bytes.into(),
            };
            watching.push(frame, n * 1500, true);
            news.recv_timeout(Duration::from_secs(8)).expect("prazo");
            let (count, picture) = screen.latest().expect("imagem");
            assert_eq!(count, u64::from(n));
            kept.push(picture);
        }
        drop(watching);
        // Mesmo depois de esgotar os quatro lugares e fechar o processo, nenhuma imagem mudou.
        for (n, picture) in (1..).zip(kept) {
            let seen = read((picture.width, picture.height), |x, y| picture.rgb(x, y));
            assert_eq!(seen, Ok(n), "{path:?}");
        }
        count += 1;
    }
    assert!(count > 0);
}
