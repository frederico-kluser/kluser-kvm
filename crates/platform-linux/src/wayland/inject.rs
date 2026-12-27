//! Aplicação de teclado e mouse pelo portal RemoteDesktop, com os eventos no fluxo EIS.
//!
//! Uma thread mantém a sessão do portal e acompanha os dispositivos; quem aplica escreve direto no
//! soquete do compositor. Tudo termina quando qualquer parte acaba: a sessão, o fluxo, o portal, a
//! sessão gráfica ou este processo. O compositor então solta o que só nós pressionávamos.
//!
//! O caminho antigo, com um pedido D-Bus por evento, não é usado: os dois compositores que o têm
//! também entregam o fluxo EIS.

use std::convert::Infallible;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ashpd::desktop::Session;
use ashpd::desktop::remote_desktop::{DeviceType, RemoteDesktop, SelectDevicesOptions};
use kkvm_input_map::{button, to_evdev};
use kkvm_platform::{
    Cancel, DeviceError, InjectError, Injector, KeyUsage, Limitation, Monitor, Phase, RepeatOwner,
    ScrollUnit, denormalize, order_monitors,
};
use reis::ei;
use reis::ei::button::ButtonState;
use reis::ei::handshake::ContextType;
use reis::ei::keyboard::KeyState;
use reis::event::{Connection, Device, DeviceCapability, EiEvent, Region};
use rustix::time::{ClockId, clock_gettime};
use tokio::time::timeout;

use super::portal::{Portal, REMOTE_DESKTOP, refused};
use super::stream::{SETUP_LIMIT, Stream, does};
use crate::detect::Environment;
use crate::session;
use crate::worker::{Quit, Worker};

/// O atalho global que para o controle pode falhar, e isso não aparece para nós: ver
/// [`super::watch`].
pub(super) const LIMITATIONS: &[Limitation] =
    &[Limitation::LocalStateUnknown, Limitation::StopByButton];

const KEYBOARD: &[DeviceCapability] = &[DeviceCapability::Keyboard];
const POINTER: &[DeviceCapability] = &[
    DeviceCapability::Pointer,
    DeviceCapability::Button,
    DeviceCapability::Scroll,
];
const ABSOLUTE: &[DeviceCapability] = &[DeviceCapability::PointerAbsolute];
const WANTED: &[DeviceCapability] = &[
    DeviceCapability::Keyboard,
    DeviceCapability::Pointer,
    DeviceCapability::Button,
    DeviceCapability::Scroll,
    DeviceCapability::PointerAbsolute,
];

/// De quanto em quanto conferir a desistência enquanto a pessoa decide no diálogo do sistema.
const CANCEL_CHECK: Duration = Duration::from_millis(50);

/// Quanto esperar por um dispositivo que o compositor está trocando, como ao mudar o arranjo de
/// monitores. Bem abaixo do prazo em que quem recebe desiste de quem controla.
const REPLACEMENT_LIMIT: Duration = Duration::from_millis(250);

const SUBPIXEL: f64 = kkvm_wire::SUBPIXEL as f64;

pub(crate) struct PortalInjector {
    stage: Arc<Stage>,
    worker: Worker,
}

/// O que a thread da sessão e quem aplica entrada compartilham.
#[derive(Default)]
struct Stage {
    set: Mutex<Set>,
    changed: Condvar,
}

#[derive(Default)]
struct Set {
    status: Status,
    connection: Option<Connection>,
    /// Só os que aceitam eventos agora.
    devices: Vec<Live>,
    sequence: u32,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Status {
    /// Esperando a pessoa ou o compositor.
    #[default]
    Opening,
    Open,
    Over(DeviceError),
}

/// Dispositivo que o compositor nos emprestou.
struct Live {
    device: Device,
    emulating: bool,
    /// Teclas ou botões que pressionamos nele, em códigos do evdev.
    held: Vec<u32>,
}

impl PortalInjector {
    /// Pede o consentimento e espera a resposta, ou a desistência de quem chama.
    pub(crate) fn open(environment: &Environment, cancel: &Cancel) -> Result<Self, DeviceError> {
        let stage = Arc::new(Stage::default());
        let worker = {
            let (environment, stage) = (environment.clone(), Arc::clone(&stage));
            Worker::spawn("kkvm-wayland-aplicacao", move |quit| async move {
                // Se a biblioteca do portal entrar em pânico, ninguém fica esperando.
                let closing = Closing(&stage);
                run(&environment, &stage, quit).await;
                drop(closing);
            })?
        };
        let mut set = stage.lock();
        loop {
            match set.status {
                Status::Open => break,
                Status::Over(error) => return Err(error),
                // Descartar a thread fecha a conexão, e o portal fecha o diálogo.
                Status::Opening if cancel.is_cancelled() => return Err(DeviceError::Declined),
                Status::Opening => set = stage.wait(set, CANCEL_CHECK),
            }
        }
        drop(set);
        Ok(Self { stage, worker })
    }

    /// Dispositivo que faz o que `needs` pede, esperando um pouco se o compositor o está trocando.
    fn device(
        &self,
        needs: &[DeviceCapability],
    ) -> Result<(MutexGuard<'_, Set>, usize), InjectError> {
        let mut set = self.stage.lock();
        let deadline = Instant::now() + REPLACEMENT_LIMIT;
        loop {
            if set.status != Status::Open {
                return Err(InjectError::Lost);
            }
            if let Some(index) = set.find(needs) {
                return Ok((set, index));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                // Daqui em diante falha na hora: quem encerra ainda vai pedir várias solturas.
                self.finish(&mut set);
                return Err(InjectError::Rejected);
            }
            set = self.stage.wait(set, left);
        }
    }

    /// Escreve um evento inteiro.
    fn write(
        &self,
        mut set: MutexGuard<'_, Set>,
        index: usize,
        event: impl FnOnce(&Device),
    ) -> Result<(), InjectError> {
        let Set {
            connection: Some(connection),
            devices,
            sequence,
            ..
        } = &mut *set
        else {
            return Err(InjectError::Lost);
        };
        let live = &mut devices[index];
        let device = live.device.device();
        if !live.emulating {
            *sequence = sequence.wrapping_add(1);
            device.start_emulating(connection.serial(), *sequence);
            live.emulating = true;
        }
        event(&live.device);
        device.frame(connection.serial(), now());
        // Um compositor que não lê o soquete também não está aplicando nada.
        if connection.flush().is_err() {
            self.finish(&mut set);
            return Err(InjectError::Lost);
        }
        Ok(())
    }

    fn press(
        &self,
        needs: &[DeviceCapability],
        code: u32,
        phase: Phase,
        event: impl FnOnce(&Device),
    ) -> Result<(), InjectError> {
        let (mut set, index) = self.device(needs)?;
        let held = &mut set.devices[index].held;
        match (held.iter().position(|held| *held == code), phase) {
            (None, Phase::Down) => held.push(code),
            (Some(at), Phase::Up) => {
                held.remove(at);
            }
            // Descida repetida, ou soltura do que não pressionamos.
            _ => return Ok(()),
        }
        self.write(set, index, event)
    }

    fn act(
        &self,
        needs: &[DeviceCapability],
        event: impl FnOnce(&Device),
    ) -> Result<(), InjectError> {
        let (set, index) = self.device(needs)?;
        self.write(set, index, event)
    }

    fn finish(&self, set: &mut Set) {
        set.end(DeviceError::Lost);
        self.worker.quit();
    }
}

impl Injector for PortalInjector {
    fn repeat(&self) -> RepeatOwner {
        RepeatOwner::System
    }

    fn key(&mut self, key: KeyUsage, phase: Phase, _: bool) -> Result<(), InjectError> {
        let code = u32::from(to_evdev(key).ok_or(InjectError::Unmapped)?);
        self.press(KEYBOARD, code, phase, |device| {
            if let Some(keyboard) = device.interface::<ei::Keyboard>() {
                keyboard.key(
                    code,
                    match phase {
                        Phase::Down => KeyState::Press,
                        Phase::Up => KeyState::Released,
                    },
                );
            }
        })
    }

    fn button(&mut self, button: u8, phase: Phase) -> Result<(), InjectError> {
        let code = button::to_evdev(button).ok_or(InjectError::Unmapped)?;
        self.press(POINTER, code, phase, |device| {
            if let Some(buttons) = device.interface::<ei::Button>() {
                buttons.button(
                    code,
                    match phase {
                        Phase::Down => ButtonState::Press,
                        Phase::Up => ButtonState::Released,
                    },
                );
            }
        })
    }

    fn move_by(&mut self, dx: i64, dy: i64) -> Result<(), InjectError> {
        // O compositor aceita frações de pixel, então nada fica acumulado aqui.
        let pixels = |amount: i64| (amount as f64 / SUBPIXEL) as f32;
        self.act(POINTER, |device| {
            if let Some(pointer) = device.interface::<ei::Pointer>() {
                pointer.motion_relative(pixels(dx), pixels(dy));
            }
        })
    }

    fn move_to(&mut self, monitor: u8, x: u32, y: u32) -> Result<(), InjectError> {
        let monitors = self.monitors();
        let target = monitors
            .get(usize::from(monitor))
            .ok_or(InjectError::Rejected)?;
        let (x, y) = denormalize(target, x, y);
        self.act(ABSOLUTE, |device| {
            if let Some(pointer) = device.interface::<ei::PointerAbsolute>() {
                pointer.motion_absolute(x as f32, y as f32);
            }
        })
    }

    fn scroll(&mut self, dx: i32, dy: i32, unit: ScrollUnit) -> Result<(), InjectError> {
        // No compositor, positivo é para baixo.
        let dy = dy.saturating_neg();
        let pixels = |amount: i32| (f64::from(amount) / SUBPIXEL) as f32;
        self.act(POINTER, |device| {
            if let Some(scroll) = device.interface::<ei::Scroll>() {
                match unit {
                    ScrollUnit::Notch120 => scroll.scroll_discrete(dx, dy),
                    ScrollUnit::Subpixel => scroll.scroll(pixels(dx), pixels(dy)),
                }
            }
        })
    }

    fn monitors(&mut self) -> Vec<Monitor> {
        self.stage.lock().monitors()
    }

    fn limitations(&self) -> Vec<Limitation> {
        let mut limitations = LIMITATIONS.to_vec();
        if self.stage.lock().monitors().is_empty() {
            limitations.push(Limitation::RelativeOnly);
        }
        limitations
    }
}

impl Drop for PortalInjector {
    fn drop(&mut self) {
        // Encerra já, sem depender da thread. Depois ela fecha a sessão do portal.
        self.finish(&mut self.stage.lock());
    }
}

impl Stage {
    fn lock(&self) -> MutexGuard<'_, Set> {
        self.set.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, set: MutexGuard<'a, Set>, limit: Duration) -> MutexGuard<'a, Set> {
        self.changed
            .wait_timeout(set, limit)
            .unwrap_or_else(PoisonError::into_inner)
            .0
    }

    fn ready(&self) -> bool {
        let set = self.lock();
        set.find(KEYBOARD).is_some() && set.find(POINTER).is_some()
    }

    /// Acompanha os dispositivos.
    fn follow(&self, event: Option<EiEvent>) -> Result<(), DeviceError> {
        let mut set = self.lock();
        match event {
            Some(EiEvent::DeviceResumed(resumed)) => set.devices.push(Live {
                device: resumed.device,
                emulating: false,
                held: Vec::new(),
            }),
            Some(EiEvent::DevicePaused(paused)) => set.remove(&paused.device)?,
            Some(EiEvent::DeviceRemoved(removed)) => set.remove(&removed.device)?,
            Some(EiEvent::SeatRemoved(_)) => return Err(DeviceError::Lost),
            _ => return Ok(()),
        }
        drop(set);
        self.changed.notify_all();
        Ok(())
    }
}

impl Set {
    fn find(&self, needs: &[DeviceCapability]) -> Option<usize> {
        self.devices
            .iter()
            .position(|live| does(&live.device, needs))
    }

    /// Deixa de usar um dispositivo. Se algo nosso estava pressionado nele, ninguém garante mais o
    /// que está pressionado, e o único fim seguro é encerrar.
    fn remove(&mut self, device: &Device) -> Result<(), DeviceError> {
        let Some(index) = self.devices.iter().position(|live| live.device == *device) else {
            return Ok(());
        };
        if self.devices.remove(index).held.is_empty() {
            Ok(())
        } else {
            Err(DeviceError::Lost)
        }
    }

    fn monitors(&self) -> Vec<Monitor> {
        let regions = match self.find(ABSOLUTE) {
            Some(index) => self.devices[index].device.regions(),
            None => &[],
        };
        let monitor = |region: &Region| {
            Some(Monitor {
                index: 0,
                x: i32::try_from(region.x).ok()?,
                y: i32::try_from(region.y).ok()?,
                width: region.width,
                height: region.height,
                scale_milli: (f64::from(region.scale) * 1_000.0).round() as u32,
                // O compositor não diz qual é o principal.
                primary: false,
            })
        };
        order_monitors(regions.iter().filter_map(monitor).collect())
    }

    /// Solta o que é nosso e se despede do compositor. Depois disso nada mais é escrito.
    fn end(&mut self, error: DeviceError) {
        if matches!(self.status, Status::Over(_)) {
            return;
        }
        self.status = Status::Over(error);
        let Some(connection) = self.connection.take() else {
            return;
        };
        for live in self.devices.drain(..).filter(|live| live.emulating) {
            let device = live.device.device();
            for code in live.held.iter().rev() {
                if let Some(keyboard) = live.device.interface::<ei::Keyboard>() {
                    keyboard.key(*code, KeyState::Released);
                } else if let Some(buttons) = live.device.interface::<ei::Button>() {
                    buttons.button(*code, ButtonState::Released);
                }
            }
            if !live.held.is_empty() {
                device.frame(connection.serial(), now());
            }
            device.stop_emulating(connection.serial());
        }
        connection.connection().disconnect();
        let _ = connection.flush();
    }
}

/// Encerra o palco quando a thread acaba, seja como for.
struct Closing<'a>(&'a Stage);

impl Drop for Closing<'_> {
    fn drop(&mut self) {
        self.0.lock().end(DeviceError::Lost);
        self.0.changed.notify_all();
    }
}

/// Mantém a sessão do portal até algo encerrar.
async fn run(environment: &Environment, stage: &Stage, mut quit: Quit) {
    let mut open = None;
    let end = tokio::select! {
        biased;
        () = quit.asked() => DeviceError::Lost,
        () = session::away(environment.system_bus.as_deref()) => DeviceError::SessionChanged,
        end = async {
            let open = open.insert(Open::ask(environment).await?);
            open.follow(stage).await
        } => match end {
            Err(error) => error,
        },
    };
    stage.lock().end(end);
    stage.changed.notify_all();
    if let Some(open) = open {
        open.close().await;
    }
}

/// Sessão de controle remoto concedida.
struct Open {
    portal: Portal,
    session: Session<RemoteDesktop>,
    stream: Stream,
}

impl Open {
    async fn ask(environment: &Environment) -> Result<Self, DeviceError> {
        let portal = Portal::open(environment, &REMOTE_DESKTOP).await?;
        let remote = RemoteDesktop::with_connection(portal.bus.clone())
            .await
            .map_err(refused)?;
        let session = remote.create_session(Default::default()).await;
        let session = session.map_err(refused)?;
        let both = DeviceType::KEYBOARD | DeviceType::POINTER;
        // Nenhuma tela é pedida, nem a permissão é guardada para a próxima vez.
        let options = SelectDevicesOptions::default().set_devices(both);
        let selected = remote.select_devices(&session, options).await;
        selected
            .and_then(|request| request.response())
            .map_err(refused)?;
        let started = remote.start(&session, None, Default::default()).await;
        let started = started.and_then(|request| request.response());
        if !started.map_err(refused)?.devices().contains(both) {
            return Err(DeviceError::Partial);
        }
        let socket = remote.connect_to_eis(&session, Default::default()).await;
        let stream = Stream::open(socket.map_err(refused)?, ContextType::Sender, WANTED).await?;
        Ok(Self {
            portal,
            session,
            stream,
        })
    }

    /// Só termina com um motivo.
    async fn follow(&mut self, stage: &Stage) -> Result<Infallible, DeviceError> {
        stage.lock().connection = Some(self.stream.connection().clone());
        timeout(SETUP_LIMIT, async {
            // Espera também pelo que ainda está a caminho, para saber se há posição absoluta.
            while !(self.stream.settled() && stage.ready()) {
                stage.follow(self.stream.next().await?)?;
            }
            Ok::<_, DeviceError>(())
        })
        .await
        .map_err(|_| DeviceError::Partial)??;
        stage.lock().status = Status::Open;
        stage.changed.notify_all();
        loop {
            tokio::select! {
                biased;
                signal = self.portal.signal() => {
                    let signal = signal?;
                    if signal.header().member().is_some_and(|member| member == "Closed") {
                        return Err(DeviceError::Lost);
                    }
                }
                event = self.stream.next() => stage.follow(event?)?,
            }
        }
    }

    async fn close(self) {
        drop(self.stream);
        self.portal.close(&self.session).await;
    }
}

/// Agora, em microssegundos do relógio que o compositor usa.
fn now() -> u64 {
    let now = clock_gettime(ClockId::Monotonic);
    now.tv_sec as u64 * 1_000_000 + now.tv_nsec as u64 / 1_000
}
