//! A escolha pelo portal de um GNOME virtual e o caminho de volta até o visor.
//! O lançador em ci/gnome.sh interage só com o seletor no barramento privado.
#![cfg(target_os = "linux")]

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use kkvm_media::{End, Format, Shared, Sharing, Studio, Watching};
use kkvm_media_linux::{Linux, Setup};
use tokio::time::{sleep, timeout};

async fn next(sharing: &Sharing) -> Shared {
    timeout(Duration::from_secs(10), sharing.next(true))
        .await
        .expect("prazo do seletor ou da imagem")
}

#[tokio::test]
#[ignore = "use ci/gnome.sh somente em uma VM descartável"]
async fn cancelar_escolher_e_pedir_de_novo() {
    assert_eq!(std::env::var("KKVM_VM_DESCARTAVEL").as_deref(), Ok("1"));
    assert_eq!(std::env::var("WAYLAND_DISPLAY").as_deref(), Ok("kkvm-test"));
    let directory = std::env::var("XDG_RUNTIME_DIR").unwrap();
    assert!(Path::new(&directory).join("portal-privado").exists());
    let studio = Linux::new(Setup {
        program: env!("CARGO_BIN_EXE_kluser-kvm-imagem").into(),
        vars: Vec::new(),
        log: Stdio::inherit,
    });

    for accept in [false, true, false] {
        let (sharing, outlet) = Sharing::new();
        let _closer = studio.share(Format::H264, outlet);
        let chosen = next(&sharing).await;
        if !accept {
            assert_eq!(chosen, Shared::Ended(End::Cancelled));
            continue;
        }
        assert!(matches!(chosen, Shared::Chosen(_)), "{chosen:?}");
        // Mesmo autorizado pelo sistema, ainda falta a ordem do motor.
        assert!(
            timeout(Duration::from_millis(200), sharing.next(true))
                .await
                .is_err()
        );
        let (watching, reel) = Watching::new(|| {});
        studio.watch(Format::H264, reel);
        let screen = watching.screen();
        sharing.begin();
        for index in 0..12 {
            let news = next(&sharing).await;
            let Shared::Frame(frame) = news else {
                panic!("faltou o quadro {index}, veio {news:?}")
            };
            assert!(index > 0 || frame.key);
            watching.push(frame, index + 1, true);
            timeout(Duration::from_secs(3), async {
                loop {
                    if let Some((shown, picture)) = screen.latest()
                        && shown > u64::from(index)
                    {
                        assert_eq!(shown, u64::from(index + 1));
                        assert_eq!((picture.width, picture.height), (1280, 720));
                        break;
                    }
                    sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .expect("cada quadro deve abrir antes do próximo");
        }
    }
}
