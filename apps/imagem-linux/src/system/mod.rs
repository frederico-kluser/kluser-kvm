//! A parte que fala com o sistema.

mod decoder;
mod encoder;
mod line;
mod node;
mod open;
mod outputs;
mod portal;
mod press;
mod probe;
mod show;
mod source;

use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;

use gst::glib;
use gst::prelude::*;
use kkvm_media::{Area, Format};
use kkvm_media_linux::protocol::{Order, Task, receive};

/// Faz o que a janela pediu, até a conversa acabar.
pub fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(task) = Task::parse(&args) else {
        return;
    };
    // A entrada padrão é a conversa, nos dois sentidos.
    let Ok(link) = std::io::stdin().as_fd().try_clone_to_owned() else {
        return;
    };
    // Uma thread que morre sozinha deixaria as outras esperando por ela com a tela capturada.
    let tell = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        tell(panic);
        end_now()
    }));
    let link = UnixStream::from(link);
    match task {
        Task::Probe => probe::run(link),
        Task::Show(format) => show::run(link, format),
        Task::Open(format) => open::run(link, format),
    }
    end_now()
}

/// Termina na hora. Um encerramento comum esperaria pelo GStreamer e pela placa de vídeo com a tela ainda
/// capturada.
fn end_now() -> ! {
    use rustix::process::{Signal, getpid, kill_process};
    // Só falharia se o processo não existisse mais.
    let _ = kill_process(getpid(), Signal::KILL);
    std::process::abort()
}

/// Ouve a janela em outra thread. Quando ela fecha a conversa ou some, este processo acaba junto, mesmo que um
/// codificador esteja travado.
fn listen(mut link: UnixStream, mut hear: impl FnMut(Order) + Send + 'static) {
    std::thread::spawn(move || {
        while let Ok(order) = receive(&mut link) {
            hear(order);
        }
        end_now()
    });
}

/// Cria um elemento do GStreamer, se ele está instalado.
fn make(name: &str, options: &[(&str, &str)]) -> Option<gst::Element> {
    let element = gst::ElementFactory::make(name).build().ok()?;
    for (option, value) in options {
        set(&element, option, value);
    }
    Some(element)
}

/// Muda uma opção. Uma que esta versão do elemento não tem é ignorada.
fn set(element: &gst::Element, name: &str, value: &str) {
    if let Some(option) = element.find_property(name)
        && let Ok(value) = glib::Value::deserialize(value, option.value_type())
    {
        element.set_property_from_value(name, &value);
    }
}

/// Uma cena do GStreamer. Descartar para tudo o que há nela.
struct Scene(gst::Pipeline);

impl Scene {
    /// Uma cena vazia, que esquece os avisos em vez de guardá-los. `broken` é chamada a cada erro.
    fn new(broken: impl Fn() + Send + Sync + 'static) -> Option<Self> {
        let scene = Self(gst::Pipeline::new());
        scene.0.bus()?.set_sync_handler(move |_, message| {
            if let gst::MessageView::Error(error) = message.view() {
                eprintln!("{}", error.error());
                broken();
            }
            gst::BusSyncReply::Drop
        });
        Some(scene)
    }
}

impl Drop for Scene {
    fn drop(&mut self) {
        let _ = self.0.set_state(gst::State::Null);
    }
}

/// Quadros de um formato, na forma em que eles andam na conexão.
fn coded(format: Format) -> gst::Caps {
    match format {
        Format::H264 => gst::Caps::builder("video/x-h264")
            .field("stream-format", "byte-stream")
            .field("alignment", "au")
            .build(),
        Format::Vp8 => gst::Caps::builder("video/x-vp8").build(),
    }
}

/// O que a pessoa escolheu no portal.
struct Choice {
    /// Número do nó no PipeWire. Depois que o nó some, outro pode recebê-lo.
    node: u32,
    /// Número que nunca se repete, se o portal o informa.
    serial: Option<u64>,
    /// Onde o monitor está.
    area: Option<Area>,
    /// Conexão com o PipeWire que só enxerga o que foi escolhido.
    remote: OwnedFd,
}
