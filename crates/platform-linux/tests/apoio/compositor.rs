//! Compositor simulado: o lado de quem serve o fluxo EIS.

use std::collections::HashMap;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use reis::PendingRequestResult;
use reis::eis;
use reis::eis::button::ButtonState;
use reis::eis::connection::DisconnectReason;
use reis::eis::device::DeviceType;
use reis::eis::handshake::ContextType;
use reis::eis::keyboard::KeyState;
use reis::enumflags2::BitFlags;
use reis::event::DeviceCapability;
use reis::handshake::EisHandshaker;
use reis::request::{Connection, Device, EisRequest, EisRequestConverter, Seat};
use rustix::event::{PollFd, PollFlags, poll};

/// Dispositivos que os compositores de verdade entregam.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Keyboard,
    Pointer,
    Absolute,
}

impl Kind {
    fn capabilities(self) -> BitFlags<DeviceCapability> {
        match self {
            Self::Keyboard => DeviceCapability::Keyboard.into(),
            Self::Pointer => {
                DeviceCapability::Pointer | DeviceCapability::Button | DeviceCapability::Scroll
            }
            Self::Absolute => DeviceCapability::PointerAbsolute.into(),
        }
    }

    /// Nada quando o dispositivo acabou de ser removido: o que ainda estava a caminho não conta.
    fn of(device: &Device) -> Option<Self> {
        [Self::Keyboard, Self::Pointer, Self::Absolute]
            .into_iter()
            .find(|kind| {
                let mut needs = kind.capabilities().iter();
                needs.all(|need| device.has_capability(need))
            })
    }
}

/// Área de um monitor no dispositivo de posição absoluta: canto, tamanho e escala.
pub type Region = (u32, u32, u32, u32, f32);

/// O que chegou de quem usa o fluxo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Did {
    Ready(Kind),
    Start(Kind, u32),
    Stop(Kind),
    Frame(Kind),
    Key(u32, bool),
    Button(u32, bool),
    Motion(f32, f32),
    Absolute(f32, f32),
    Notches(i32, i32),
    Scroll(f32, f32),
    Disconnect,
    /// Respondeu a [`Stream::ask`].
    Answered,
    /// O soquete fechou.
    Gone,
}

/// Um cliente ligado. O teste escreve por aqui; o que o cliente manda chega como [`Did`].
#[derive(Clone)]
pub struct Stream {
    pub role: ContextType,
    connection: Connection,
    seat: Seat,
    regions: Arc<Vec<Region>>,
    devices: Arc<Mutex<HashMap<Kind, Device>>>,
}

impl Stream {
    pub fn add(&self, kind: Kind) {
        let device = self.seat.add_device(
            Some("simulado"),
            DeviceType::Virtual,
            kind.capabilities(),
            |device| {
                if kind == Kind::Absolute {
                    for (x, y, width, height, scale) in self.regions.iter().copied() {
                        device.device().region(x, y, width, height, scale);
                    }
                }
            },
        );
        // Quem aplica entrada confirma o dispositivo antes; quem captura já pode receber.
        if self.role == ContextType::Receiver {
            device.resumed();
        }
        self.devices.lock().unwrap().insert(kind, device);
        self.flush();
    }

    fn on(&self, kind: Kind, act: impl FnOnce(&Device)) {
        act(&self.devices.lock().unwrap()[&kind]);
        self.flush();
    }

    pub fn flush(&self) {
        // Um cliente que já saiu não é erro do teste.
        let _ = self.connection.flush();
    }

    /// Pergunta algo que o cliente só responde depois de tratar tudo o que já recebeu.
    pub fn ask(&self) {
        self.connection.connection().ping(1);
        self.flush();
    }

    pub fn resume(&self, kind: Kind) {
        self.on(kind, Device::resumed);
    }

    pub fn pause(&self, kind: Kind) {
        self.on(kind, Device::paused);
    }

    pub fn remove(&self, kind: Kind) {
        let device = self.devices.lock().unwrap().remove(&kind).unwrap();
        device.remove();
        self.flush();
    }

    pub fn remove_seat(&self) {
        self.seat.remove();
        self.flush();
    }

    pub fn disconnect(&self) {
        self.connection
            .disconnected(DisconnectReason::Disconnected, None);
    }

    /// Começa a ativação `id` em um dispositivo.
    pub fn start(&self, kind: Kind, id: u32) {
        self.on(kind, |device| device.start_emulating(id));
    }

    /// Começa a ativação `id` como os compositores fazem: ponteiro e teclado.
    pub fn activate(&self, id: u32) {
        self.start(Kind::Pointer, id);
        self.start(Kind::Keyboard, id);
    }

    pub fn deactivate(&self) {
        self.on(Kind::Pointer, Device::stop_emulating);
        self.on(Kind::Keyboard, Device::stop_emulating);
    }

    fn event(&self, kind: Kind, act: impl FnOnce(&Device)) {
        self.on(kind, |device| {
            act(device);
            device.frame(super::monotonic());
        });
    }

    pub fn key(&self, code: u32, down: bool) {
        self.event(Kind::Keyboard, |device| {
            let state = if down {
                KeyState::Press
            } else {
                KeyState::Released
            };
            device
                .interface::<eis::Keyboard>()
                .unwrap()
                .key(code, state);
        });
    }

    pub fn button(&self, code: u32, down: bool) {
        self.event(Kind::Pointer, |device| {
            let state = if down {
                ButtonState::Press
            } else {
                ButtonState::Released
            };
            device
                .interface::<eis::Button>()
                .unwrap()
                .button(code, state);
        });
    }

    pub fn motion(&self, dx: f32, dy: f32) {
        self.event(Kind::Pointer, |device| {
            let pointer = device.interface::<eis::Pointer>().unwrap();
            pointer.motion_relative(dx, dy);
        });
    }

    pub fn notches(&self, dx: i32, dy: i32) {
        self.event(Kind::Pointer, |device| {
            let scroll = device.interface::<eis::Scroll>().unwrap();
            scroll.scroll_discrete(dx, dy);
        });
    }

    pub fn scroll(&self, dx: f32, dy: f32) {
        self.event(Kind::Pointer, |device| {
            device.interface::<eis::Scroll>().unwrap().scroll(dx, dy);
        });
    }
}

/// Atende um cliente até ele sair. Depois do vínculo cria os dispositivos de `kinds`.
pub fn serve(
    socket: UnixStream,
    kinds: Vec<Kind>,
    regions: Vec<Region>,
    streams: Sender<Stream>,
    did: Sender<(Instant, Did)>,
) {
    let context = eis::Context::new(socket).unwrap();
    let mut hello = Some(EisHandshaker::new(&context, 1));
    let mut client: Option<(EisRequestConverter, Stream)> = None;
    let note = |what| {
        let _ = did.send((Instant::now(), what));
    };
    let about = |device: &Device, what: &dyn Fn(Kind) -> Did| {
        if let Some(kind) = Kind::of(device) {
            note(what(kind));
        }
    };
    loop {
        poll(&mut [PollFd::new(&context.as_fd(), PollFlags::IN)], None).unwrap();
        // O que chegou antes do fim ainda vale. A leitura falha mesmo tendo lido algo.
        let gone = context.read().is_err();
        while let Some(request) = context.pending_request() {
            let request = match request {
                PendingRequestResult::Request(request) => request,
                PendingRequestResult::InvalidObject(_) => continue,
                PendingRequestResult::ParseError(error) => panic!("fora do protocolo: {error}"),
            };
            let Some((converter, stream)) = &mut client else {
                let handshaker = hello.as_mut().unwrap();
                let Some(answer) = handshaker.handle_request(request).unwrap() else {
                    continue;
                };
                hello = None;
                let converter = EisRequestConverter::new(&context, answer, 1);
                let connection = converter.handle().clone();
                let every = [Kind::Keyboard, Kind::Pointer, Kind::Absolute];
                let seat = connection.add_seat(
                    Some("simulado"),
                    every
                        .map(Kind::capabilities)
                        .into_iter()
                        .fold(BitFlags::empty(), |all, some| all | some),
                );
                let stream = Stream {
                    role: connection.context_type(),
                    connection,
                    seat,
                    regions: Arc::new(regions.clone()),
                    devices: Arc::default(),
                };
                stream.flush();
                client = Some((converter, stream));
                continue;
            };
            if matches!(request, eis::Request::Pingpong(..)) {
                note(Did::Answered);
                continue;
            }
            converter.handle_request(request).unwrap();
            while let Some(request) = converter.next_request() {
                match request {
                    EisRequest::Bind(_) => {
                        for kind in &kinds {
                            stream.add(*kind);
                        }
                        let _ = streams.send(stream.clone());
                    }
                    EisRequest::Ready(ready) => {
                        about(&ready.device, &Did::Ready);
                        ready.device.resumed();
                        stream.flush();
                    }
                    EisRequest::Disconnect => note(Did::Disconnect),
                    EisRequest::DeviceStartEmulating(start) => {
                        about(&start.device, &|kind| Did::Start(kind, start.sequence));
                    }
                    EisRequest::DeviceStopEmulating(stop) => about(&stop.device, &Did::Stop),
                    EisRequest::Frame(frame) => {
                        let age = super::monotonic().abs_diff(frame.time);
                        assert!(age < 60_000_000, "relógio errado: {age} µs de diferença");
                        about(&frame.device, &Did::Frame);
                    }
                    EisRequest::KeyboardKey(key) => {
                        note(Did::Key(key.key, key.state == KeyState::Press));
                    }
                    EisRequest::Button(button) => {
                        note(Did::Button(
                            button.button,
                            button.state == ButtonState::Press,
                        ));
                    }
                    EisRequest::PointerMotion(motion) => note(Did::Motion(motion.dx, motion.dy)),
                    EisRequest::PointerMotionAbsolute(motion) => {
                        note(Did::Absolute(motion.dx_absolute, motion.dy_absolute));
                    }
                    EisRequest::ScrollDiscrete(scroll) => {
                        note(Did::Notches(scroll.discrete_dx, scroll.discrete_dy));
                    }
                    EisRequest::ScrollDelta(scroll) => note(Did::Scroll(scroll.dx, scroll.dy)),
                    other => panic!("pedido inesperado: {other:?}"),
                }
            }
        }
        if gone {
            return note(Did::Gone);
        }
    }
}
