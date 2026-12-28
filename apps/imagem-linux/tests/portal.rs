//! O processo instalado, em barramento e PipeWire privados. Só ci/imagem-linux.sh roda isto.
#![cfg(target_os = "linux")]

#[path = "portal/continua.rs"]
mod continua;
#[path = "portal/perfil.rs"]
mod perfil;
#[path = "portal/superficie.rs"]
mod superficie;

use std::collections::HashMap;
use std::os::unix::net::UnixStream;
use std::process::Stdio;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ashpd::PortalError;
use kkvm_media::{End, Format, Shared, Sharing, Studio};
use kkvm_media_linux::{Linux, Setup};
use zbus::connection::Builder;
use zbus::message::Header;
use zbus::wire::{ObjectPath, OwnedFd, OwnedObjectPath, OwnedVariant, Variant};
use zbus::{Connection, interface};

type Options = HashMap<String, OwnedVariant>;
type Results<'a> = HashMap<&'a str, Variant<'a>>;
const PATH: &str = "/org/freedesktop/portal/desktop";
const CANCEL: u32 = 0;
const WINDOW: u32 = 1;
const REPLACED: u32 = 2;
const MONITOR: u32 = 3;
const WAIT: u32 = 4;
const REQUESTED: u32 = 5;

struct Portal {
    answer: Arc<AtomicU32>,
    opened: Arc<AtomicU32>,
    stream: Arc<Mutex<Option<Stream>>>,
}

#[derive(Clone, Copy)]
struct Stream {
    node: u32,
    serial: u64,
    size: (i32, i32),
}

fn handle(header: &Header<'_>, options: &Options, kind: &str) -> OwnedObjectPath {
    let name = header.sender().unwrap().as_str();
    let client = name.trim_start_matches(':').replace('.', "_");
    let key = if kind == "session" {
        "session_handle_token"
    } else {
        "handle_token"
    };
    let Variant::Str(token) = &*options[key] else {
        panic!("token ausente")
    };
    let path = format!("{PATH}/{kind}/{client}/{}", token.as_str());
    ObjectPath::try_from(path).unwrap().into()
}

async fn reply(
    bus: &Connection,
    header: &Header<'_>,
    options: &Options,
    result: u32,
    fields: Results<'_>,
) -> Result<OwnedObjectPath, PortalError> {
    let request = handle(header, options, "request");
    bus.emit_signal(
        header.sender(),
        &request,
        "org.freedesktop.portal.Request",
        "Response",
        &(result, fields),
    )
    .await?;
    Ok(request)
}

#[interface(name = "org.freedesktop.portal.ScreenCast", spawn = false)]
impl Portal {
    #[zbus(property, name = "version")]
    async fn version(&self) -> u32 {
        5
    }

    #[zbus(property)]
    async fn available_source_types(&self) -> u32 {
        3
    }

    #[zbus(property)]
    async fn available_cursor_modes(&self) -> u32 {
        3
    }

    async fn create_session(
        &self,
        options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<OwnedObjectPath, PortalError> {
        let session = handle(&header, &options, "session");
        let result =
            Results::from([("session_handle", Variant::from(session.as_str().to_owned()))]);
        reply(bus, &header, &options, 0, result).await
    }

    async fn select_sources(
        &self,
        _session: ObjectPath<'_>,
        options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<OwnedObjectPath, PortalError> {
        assert!(matches!(&*options["types"], Variant::U32(1)));
        assert!(matches!(&*options["multiple"], Variant::Bool(false)));
        assert!(matches!(&*options["cursor_mode"], Variant::U32(2)));
        assert!(matches!(&*options["persist_mode"], Variant::U32(0)));
        assert!(!options.contains_key("restore_token"));
        reply(bus, &header, &options, 0, Results::new()).await
    }

    async fn start(
        &self,
        _session: ObjectPath<'_>,
        _parent: &str,
        options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<OwnedObjectPath, PortalError> {
        if self.answer.load(Ordering::SeqCst) == WAIT {
            self.answer.store(REQUESTED, Ordering::SeqCst);
            while self.answer.load(Ordering::SeqCst) == REQUESTED {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
        let answer = self.answer.load(Ordering::SeqCst);
        if answer == CANCEL {
            return reply(bus, &header, &options, 1, Results::new()).await;
        }
        let kind = if answer == WINDOW { 2u32 } else { 1 };
        let stream = self.stream.lock().unwrap().expect("fonte do monitor");
        let serial = stream.serial + u64::from(answer == REPLACED);
        let properties = Results::from([
            ("source_type", kind.into()),
            ("pipewire-serial", serial.into()),
            ("size", stream.size.into()),
            ("position", (0i32, 0i32).into()),
        ]);
        let result = Results::from([("streams", Variant::from(vec![(stream.node, properties)]))]);
        reply(bus, &header, &options, 0, result).await
    }

    #[zbus(name = "OpenPipeWireRemote")]
    async fn open_pipe_wire_remote(&self, _session: ObjectPath<'_>, _options: Options) -> OwnedFd {
        self.opened.fetch_add(1, Ordering::SeqCst);
        let socket = std::path::PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap())
            .join("pipewire-0");
        std::os::fd::OwnedFd::from(UnixStream::connect(socket).unwrap()).into()
    }
}

fn test_source(source: &str) -> Stream {
    let (node, serial) = source.split_once(' ').unwrap();
    Stream {
        node: node.parse().unwrap(),
        serial: serial.parse().unwrap(),
        size: (640, 360),
    }
}

/// Portal privado da janela que vai mostrar o padrão de teste. Um pedido de
/// imagem não escolhe a fonte. A bancada precisa autorizar o seletor à parte.
#[tokio::test]
#[ignore = "exige as janelas e a fonte virtual de ci/instalado.sh"]
async fn seletor_da_instalacao() {
    use std::{env, fs, path::PathBuf};

    assert_eq!(env::var("KKVM_VM_DESCARTAVEL").as_deref(), Ok("1"));
    let lab = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").unwrap());
    assert_eq!(lab, PathBuf::from(env::var_os("HOME").unwrap()));
    assert!(lab.join("privado").is_file());
    let answer = Arc::new(AtomicU32::new(WAIT));
    let opened = Arc::new(AtomicU32::new(0));
    let stream = test_source(&env::var("KKVM_FONTE").unwrap());
    let portal = Portal {
        answer: answer.clone(),
        opened: opened.clone(),
        stream: Arc::new(Mutex::new(Some(stream))),
    };
    let _bus = Builder::session()
        .name("org.freedesktop.portal.Desktop")
        .serve_at(PATH, portal)
        .build()
        .await
        .unwrap();
    fs::write(lab.join("seletor-pronto"), []).unwrap();
    let start = std::time::Instant::now();
    let mut chosen = false;
    while !lab.join("concluir").exists() {
        assert!(start.elapsed() < Duration::from_secs(95));
        if !chosen {
            assert_eq!(opened.load(Ordering::SeqCst), 0);
            if answer.load(Ordering::SeqCst) == REQUESTED {
                let pending = lab.join("pedido");
                if !pending.exists() {
                    fs::write(pending, []).unwrap();
                }
                if lab.join("autorizar").exists() {
                    chosen = true;
                    answer.store(MONITOR, Ordering::SeqCst);
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(chosen);
    assert_eq!(opened.load(Ordering::SeqCst), 1);
    fs::write(lab.join("seletor-conferido"), []).unwrap();
}

async fn next(sharing: &Sharing) -> Shared {
    tokio::time::timeout(Duration::from_secs(10), sharing.next(true))
        .await
        .expect("prazo do processo")
}

#[tokio::test]
#[ignore = "precisa do barramento e da fonte sintética de ci/imagem-linux.sh"]
async fn seletor_e_captura() {
    let source = std::env::var("KKVM_FONTE").expect("use ci/imagem-linux.sh");
    let profile = source == "numerada";
    let stream = Arc::new(Mutex::new((!profile).then(|| test_source(&source))));
    let answer = Arc::new(AtomicU32::new(CANCEL));
    let opened = Arc::new(AtomicU32::new(0));
    let portal = Portal {
        answer: answer.clone(),
        opened: opened.clone(),
        stream: stream.clone(),
    };
    let _bus = Builder::session()
        .name("org.freedesktop.portal.Desktop")
        .serve_at(PATH, portal)
        .build()
        .await
        .unwrap();
    let studio = Linux::new(Setup {
        program: if std::env::var("KKVM_PACOTE_LINUX").as_deref() == Ok("1") {
            "/opt/kluser-kvm/kluser-kvm-imagem".into()
        } else {
            env!("CARGO_BIN_EXE_kluser-kvm-imagem").into()
        },
        vars: Vec::new(),
        log: Stdio::inherit,
    });
    if profile {
        answer.store(MONITOR, Ordering::SeqCst);
        let trials = tokio::task::spawn_blocking(move || perfil::run(Arc::new(studio), &stream))
            .await
            .unwrap();
        assert_eq!(opened.load(Ordering::SeqCst), trials);
        return;
    }
    for (choice, result, count) in [
        (CANCEL, End::Cancelled, 0),
        (WINDOW, End::Denied, 0),
        (REPLACED, End::SourceGone, 1),
    ] {
        answer.store(choice, Ordering::SeqCst);
        let (sharing, outlet) = Sharing::new();
        let _closer = studio.share(Format::H264, outlet);
        assert_eq!(
            next(&sharing).await,
            Shared::Ended(result),
            "resposta {choice}"
        );
        assert_eq!(opened.load(Ordering::SeqCst), count);
    }
    answer.store(MONITOR, Ordering::SeqCst);
    for format in [Format::H264, Format::Vp8] {
        let (sharing, outlet) = Sharing::new();
        let _closer = studio.share(format, outlet);
        let first = next(&sharing).await;
        assert!(matches!(first, Shared::Chosen(None)), "{first:?}");
        // Sem o compositor, as coordenadas do portal sozinhas não autorizam o modo absoluto.
        assert!(
            tokio::time::timeout(Duration::from_millis(200), sharing.next(true))
                .await
                .is_err()
        );
        sharing.begin();
        for i in 0..12 {
            let Shared::Frame(frame) = next(&sharing).await else {
                panic!("faltou quadro {i}")
            };
            assert!(!frame.bytes.is_empty() && (i > 0 || frame.key));
        }
    }
    assert_eq!(opened.load(Ordering::SeqCst), 3);
    if let Ok(seconds) = std::env::var("KKVM_VIDEO_SEGUNDOS") {
        let duration = Duration::from_secs(seconds.parse().unwrap());
        tokio::task::spawn_blocking(move || continua::run(Arc::new(studio), duration))
            .await
            .unwrap();
        assert_eq!(opened.load(Ordering::SeqCst), 4);
    }
}
