//! Captura pelo portal InputCapture.
//!
//! O compositor só retém a entrada quando o ponteiro cruza uma barreira, e avisa por dois caminhos:
//! um sinal do portal e o começo do fluxo EIS. Só os dois juntos, da mesma ativação, valem como
//! captura. Uma thread cuida de uma captura e termina com ela, então nada rearma sozinho e uma
//! ativação atrasada não encontra ninguém.

use std::cell::Cell;
use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ashpd::desktop::Session;
use ashpd::desktop::input_capture::{
    Barrier, BarrierID, Capabilities, CreateSessionOptions, DisableOptions, InputCapture,
    ReleaseOptions, StartOptions,
};
use futures_util::FutureExt;
use kkvm_input_map::to_evdev;
use kkvm_platform::{
    Capture, CaptureOptions, DeviceError, Function, Limitation, Phase, Purpose, Tap, TapState,
};
use reis::ei::button::ButtonState;
use reis::ei::handshake::ContextType;
use reis::ei::keyboard::KeyState;
use reis::event::{DeviceCapability, EiEvent};
use tokio::time::{Instant, sleep_until, timeout};
use zbus::Message;
use zbus::wire::{ObjectPath, Variant};

use super::portal::{INPUT_CAPTURE, Portal, refused};
use super::stream::{SETUP_LIMIT, Stream, does};
use super::{GOODBYE, check};
use crate::barrier::{Zone, right_edge};
use crate::detect::Environment;
use crate::engage::{Engagement, Part};
use crate::relay::Relay;
use crate::session;
use crate::worker::{Quit, Worker};

/// O compositor guarda para si alguns atalhos, como o que encerra a captura no KDE Plasma.
pub(super) const LIMITATIONS: &[Limitation] = &[
    Limitation::CrossEdge,
    Limitation::SystemShortcuts,
    Limitation::LocalStateUnknown,
];

const POINTER: &[DeviceCapability] = &[
    DeviceCapability::Pointer,
    DeviceCapability::Button,
    DeviceCapability::Scroll,
];
const KEYBOARD: &[DeviceCapability] = &[DeviceCapability::Keyboard];
const WANTED: &[DeviceCapability] = &[
    DeviceCapability::Pointer,
    DeviceCapability::Button,
    DeviceCapability::Scroll,
    DeviceCapability::Keyboard,
];

/// Quanto os avisos de uma mesma ativação podem demorar entre si. Nesse intervalo o compositor já
/// retém a entrada e a pessoa não vê nada acontecer.
const PAIRING_LIMIT: Duration = Duration::from_secs(1);

pub(crate) struct PortalCapture {
    environment: Environment,
    /// Nada do que desceu durante a captura continua pressionado.
    neutral: Arc<AtomicBool>,
    running: Option<Worker>,
}

impl PortalCapture {
    pub(crate) fn open(environment: &Environment) -> Result<Self, DeviceError> {
        let answer = check(environment, Function::Control, &Cell::default());
        if answer.backend.is_none() {
            return Err(DeviceError::Unsupported);
        }
        Ok(Self {
            environment: environment.clone(),
            neutral: Arc::new(AtomicBool::new(true)),
            running: None,
        })
    }
}

impl Capture for PortalCapture {
    fn start(&mut self, options: CaptureOptions, tap: Arc<dyn Tap>) -> Result<(), DeviceError> {
        self.stop();
        if options.purpose == Purpose::Rehearsal {
            return Err(DeviceError::Unsupported);
        }
        let exit = to_evdev(options.exit_key).ok_or(DeviceError::Unsupported)?;
        let environment = self.environment.clone();
        self.neutral = Arc::new(AtomicBool::new(true));
        let neutral = Arc::clone(&self.neutral);
        let worker = Worker::spawn("kkvm-wayland-captura", move |quit| async move {
            let job = run(&environment, exit.into(), Arc::clone(&tap), &neutral, quit);
            // Um portal fora do protocolo derruba a biblioteca. A conexão já caiu junto.
            if AssertUnwindSafe(job).catch_unwind().await.is_err() {
                tap.state(TapState::Lost(DeviceError::Lost));
            }
        })?;
        self.running = Some(worker);
        Ok(())
    }

    fn is_neutral(&mut self) -> bool {
        // O que já estava pressionado ao cruzar a borda o compositor não conta, e isso é dito em
        // `limitations`. Continua sendo daqui.
        self.neutral.load(Ordering::Acquire)
    }

    fn release(&mut self) {
        if let Some(worker) = &self.running {
            worker.quit();
        }
    }

    fn stop(&mut self) {
        self.running = None;
    }

    fn limitations(&self) -> Vec<Limitation> {
        LIMITATIONS.to_vec()
    }
}

/// Uma captura, do pedido ao portal até a devolução.
async fn run(
    environment: &Environment,
    exit: u32,
    tap: Arc<dyn Tap>,
    neutral: &AtomicBool,
    mut quit: Quit,
) {
    let mut relay = Relay::new(tap);
    let mut armed = None;
    // `None` quando quem encerra é quem usa a captura, que não precisa ser avisado.
    let end = tokio::select! {
        biased;
        () = quit.asked() => None,
        () = session::away(environment.system_bus.as_deref()) => {
            Some(TapState::Lost(DeviceError::SessionChanged))
        }
        end = async {
            let armed = armed.insert(Armed::open(environment).await?);
            armed.follow(&mut relay, exit, neutral).await
        } => Some(match end {
            Ok(()) => TapState::Disengaged,
            Err(error) => TapState::Lost(error),
        }),
    };
    // Primeiro devolver, depois contar, e só então esperar pela limpeza do portal.
    let left = match armed {
        Some(armed) => Some(armed.release().await),
        None => None,
    };
    relay.finish(end);
    neutral.store(true, Ordering::Release);
    if let Some((portal, session)) = left {
        portal.close(&session).await;
    }
}

/// Sessão do portal pronta para começar quando o ponteiro cruzar a barreira.
struct Armed {
    portal: Portal,
    capture: InputCapture,
    session: Session<InputCapture>,
    stream: Stream,
    engagement: Engagement,
}

impl Armed {
    async fn open(environment: &Environment) -> Result<Self, DeviceError> {
        let portal = Portal::open(environment, &INPUT_CAPTURE).await?;
        let capture = InputCapture::with_connection(portal.bus.clone())
            .await
            .map_err(refused)?;
        let both = Capabilities::KEYBOARD | Capabilities::POINTER;
        let (session, granted) = if portal.version >= 2 {
            let session = capture.create_session2(Default::default()).await;
            let session = session.map_err(refused)?;
            let options = StartOptions::default().set_capabilities(both);
            let started = capture.start(&session, None, options).await;
            let started = started.and_then(|request| request.response());
            (session, started.map_err(refused)?.capabilities())
        } else {
            let options = CreateSessionOptions::default().set_capabilities(both);
            let created = capture.create_session(None, options).await;
            created.map_err(refused)?
        };
        if !granted.contains(both) {
            return Err(DeviceError::Partial);
        }
        let socket = capture.connect_to_eis(&session, Default::default()).await;
        let mut stream =
            Stream::open(socket.map_err(refused)?, ContextType::Receiver, WANTED).await?;
        timeout(SETUP_LIMIT, devices(&mut stream))
            .await
            .map_err(|_| DeviceError::Partial)??;
        let armed = Self {
            portal,
            capture,
            session,
            stream,
            engagement: Engagement::default(),
        };
        armed.arm().await?;
        Ok(armed)
    }

    /// Põe as barreiras e liga a captura, que ainda depende de a pessoa cruzar uma delas.
    async fn arm(&self) -> Result<(), DeviceError> {
        let zones = self.capture.zones(&self.session, Default::default()).await;
        let zones = zones.and_then(|request| request.response());
        let zones = zones.map_err(refused)?;
        let areas: Vec<Zone> = zones
            .regions()
            .iter()
            .map(|region| Zone {
                x: region.x_offset(),
                y: region.y_offset(),
                width: region.width(),
                height: region.height(),
            })
            .collect();
        let barriers: Vec<Barrier> = (1..)
            .filter_map(BarrierID::new)
            .zip(right_edge(&areas))
            .map(|(id, line)| Barrier::new(id, line))
            .collect();
        let placed = self
            .capture
            .set_pointer_barriers(
                &self.session,
                &barriers,
                zones.zone_set(),
                Default::default(),
            )
            .await;
        let placed = placed.and_then(|request| request.response());
        // Uma recusa entre várias só encurta a borda. Todas recusadas, não há por onde começar.
        if placed.map_err(refused)?.failed_barriers().len() >= barriers.len() {
            return Err(DeviceError::Unsupported);
        }
        self.capture
            .enable(&self.session, Default::default())
            .await
            .map_err(refused)
    }

    /// Entrega a entrada até algo encerrar. `Ok` quando ela foi ou deve ser devolvida em ordem.
    async fn follow(
        &mut self,
        relay: &mut Relay,
        exit: u32,
        neutral: &AtomicBool,
    ) -> Result<(), DeviceError> {
        let mut engaged = false;
        let mut deadline = None;
        loop {
            let input = tokio::select! {
                biased;
                signal = self.portal.signal() => {
                    if self.told(&signal?)? {
                        return Ok(());
                    }
                    None
                }
                event = self.stream.next() => event?,
                () = sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => {
                    return Err(DeviceError::Lost);
                }
            };
            if let Some(event) = input {
                let over = self.input(event, relay, engaged, exit)?;
                neutral.store(relay.neutral(), Ordering::Release);
                if over {
                    return Ok(());
                }
            }
            if !engaged && self.engagement.complete() {
                engaged = true;
                deadline = None;
                relay.engaged();
            } else if !engaged && deadline.is_none() && self.engagement.begun() {
                deadline = Some(Instant::now() + PAIRING_LIMIT);
            }
        }
    }

    /// Trata um sinal do portal. Verdadeiro quando ele devolve a entrada.
    fn told(&mut self, signal: &Message) -> Result<bool, DeviceError> {
        let header = signal.header();
        match header.member().map(|member| member.as_str()) {
            Some("Activated") => {
                let body = signal.body();
                let (_, details): (ObjectPath<'_>, HashMap<&str, Variant<'_>>) =
                    body.deserialize().map_err(|_| DeviceError::Lost)?;
                // Sem o número não há como saber se o fluxo é o mesmo.
                let Some(Variant::U32(id)) = details.get("activation_id") else {
                    return Err(DeviceError::Lost);
                };
                self.engagement.activated(*id);
                Ok(false)
            }
            Some("Deactivated" | "Disabled") => Ok(true),
            // Com outro arranjo de monitores, a barreira está no lugar errado.
            Some("ZonesChanged" | "Closed") => Err(DeviceError::Lost),
            _ => Ok(false),
        }
    }

    /// Trata um evento do compositor. Verdadeiro quando a entrada deve ser devolvida.
    fn input(
        &mut self,
        event: EiEvent,
        relay: &mut Relay,
        engaged: bool,
        exit: u32,
    ) -> Result<bool, DeviceError> {
        // O compositor não aceita de volta um evento só, então a resposta vale para tudo.
        Ok(match event {
            EiEvent::DeviceStartEmulating(start) => {
                for (part, needs) in [(Part::Keyboard, KEYBOARD), (Part::Pointer, POINTER)] {
                    if does(&start.device, needs) {
                        self.engagement.started(part, start.sequence);
                    }
                }
                false
            }
            EiEvent::DeviceStopEmulating(_) => self.engagement.begun(),
            EiEvent::SeatRemoved(_) => return Err(DeviceError::Lost),
            // Enquanto só armada, o compositor pode trocar um dispositivo à vontade.
            EiEvent::DeviceRemoved(_) | EiEvent::DevicePaused(_) if self.engagement.begun() => {
                return Err(DeviceError::Lost);
            }
            EiEvent::KeyboardKey(key) => {
                let phase = match key.state {
                    KeyState::Press => Phase::Down,
                    KeyState::Released => Phase::Up,
                };
                // A tecla de saída vale desde que o compositor retém a entrada, mesmo que o aviso
                // do portal ainda não tenha chegado, e seja qual for a resposta.
                let leaving = key.key == exit && phase == Phase::Down;
                let over = (engaged || leaving) && relay.key(key.key, phase);
                over || leaving
            }
            _ if !engaged => false,
            EiEvent::Button(button) => relay.button(
                button.button,
                match button.state {
                    ButtonState::Press => Phase::Down,
                    ButtonState::Released => Phase::Up,
                },
            ),
            EiEvent::PointerMotion(motion) => relay.motion(motion.dx, motion.dy),
            EiEvent::ScrollDelta(scroll) => relay.scroll(scroll.dx, scroll.dy),
            EiEvent::ScrollDiscrete(scroll) => {
                relay.notches(scroll.discrete_dx, scroll.discrete_dy)
            }
            _ => false,
        })
    }

    /// Devolve a entrada, sem esperar resposta, e entrega o que ainda falta fechar.
    async fn release(self) -> (Portal, Session<InputCapture>) {
        // O fim do fluxo já devolve a entrada, sem depender do barramento. É assim no KDE Plasma e
        // no GNOME desde o 49, e um mais antigo não chega até aqui. Os pedidos são o segundo caminho.
        drop(self.stream);
        let release = ReleaseOptions::default().set_activation_id(self.engagement.id());
        let release = (&self.session, release);
        let disable = (&self.session, DisableOptions::default());
        let _ = timeout(GOODBYE, async {
            let _ = self.capture.call_noreply("Release", &release).await;
            let _ = self.capture.call_noreply("Disable", &disable).await;
        })
        .await;
        (self.portal, self.session)
    }
}

/// Espera o compositor entregar teclado e ponteiro.
async fn devices(stream: &mut Stream) -> Result<(), DeviceError> {
    let (mut keyboard, mut pointer) = (false, false);
    while !(keyboard && pointer) {
        if let Some(EiEvent::DeviceResumed(resumed)) = stream.next().await? {
            keyboard |= does(&resumed.device, KEYBOARD);
            pointer |= does(&resumed.device, POINTER);
        }
    }
    Ok(())
}
