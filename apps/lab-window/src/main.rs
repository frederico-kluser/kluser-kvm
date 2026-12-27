//! Janela de ensaio.
//!
//! Relata na saída padrão, uma linha por evento, somente o que o sistema entregou a ela enquanto
//! estava focada. É a testemunha dos testes de adaptadores: prova entrega observada, e não apenas
//! que a API aceitou o pedido. Não observa outros aplicativos e deve receber só entrada sintética.
//!
//! ```text
//! kkvm-lab-window [--segundos N] [--tela-cheia] [--sem-moldura]
//! ```
//!
//! Linhas emitidas:
//!
//! ```text
//! pronta <largura> <altura> <escala>
//! foco <0|1>
//! tecla <código físico> <desce|sobe> <0|1 repetição> <texto entre aspas>
//! botao <nome> <desce|sobe> <x> <y>
//! ponteiro <x> <y>
//! roda <linhas|pixels> <dx> <dy>
//! fim
//! ```

#![forbid(unsafe_code)]

use std::io::Write;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, OwnedDisplayHandle};
use winit::keyboard::PhysicalKey;
use winit::window::{Fullscreen, Window, WindowId};

struct Lab {
    deadline: Instant,
    fullscreen: bool,
    decorations: bool,
    context: softbuffer::Context<OwnedDisplayHandle>,
    surface: Option<softbuffer::Surface<OwnedDisplayHandle, Rc<Window>>>,
    window: Option<Rc<Window>>,
    cursor: PhysicalPosition<f64>,
}

fn say(line: std::fmt::Arguments<'_>) {
    let mut out = std::io::stdout().lock();
    // Quem lê pode ter ido embora; a janela só precisa terminar no prazo.
    let _ = writeln!(out, "{line}").and_then(|()| out.flush());
}

fn phase(state: ElementState) -> &'static str {
    match state {
        ElementState::Pressed => "desce",
        ElementState::Released => "sobe",
    }
}

impl Lab {
    fn paint(&mut self) {
        let (Some(window), Some(surface)) = (&self.window, &mut self.surface) else {
            return;
        };
        let size = window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return;
        };
        if surface.resize(w, h).is_ok()
            && let Ok(mut buffer) = surface.buffer_mut()
        {
            buffer.fill(0x0020_2830);
            let _ = buffer.present();
        }
    }
}

impl ApplicationHandler for Lab {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title("Kluser KVM · janela de ensaio")
            .with_inner_size(LogicalSize::new(640.0, 400.0))
            .with_decorations(self.decorations)
            .with_fullscreen(self.fullscreen.then_some(Fullscreen::Borderless(None)));
        let window = match events.create_window(attributes) {
            Ok(window) => Rc::new(window),
            Err(error) => {
                say(format_args!("erro {error}"));
                events.exit();
                return;
            }
        };
        self.surface = softbuffer::Surface::new(&self.context, Rc::clone(&window)).ok();
        window.focus_window();
        window.request_redraw();
        let size = window.inner_size();
        say(format_args!(
            "pronta {} {} {}",
            size.width,
            size.height,
            window.scale_factor()
        ));
        self.window = Some(window);
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::RedrawRequested | WindowEvent::Resized(_) => self.paint(),
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::Focused(on) => say(format_args!("foco {}", u8::from(on))),
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => {
                let code = match event.physical_key {
                    PhysicalKey::Code(code) => format!("{code:?}"),
                    PhysicalKey::Unidentified(raw) => format!("{raw:?}").replace(' ', ""),
                };
                let text = event.text.as_deref().unwrap_or_default();
                let repeat = u8::from(event.repeat);
                say(format_args!(
                    "tecla {code} {} {repeat} {text:?}",
                    phase(event.state)
                ));
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = position;
                say(format_args!("ponteiro {:.1} {:.1}", position.x, position.y));
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let button = format!("{button:?}").replace(' ', "");
                let PhysicalPosition { x, y } = self.cursor;
                say(format_args!(
                    "botao {button} {} {x:.1} {y:.1}",
                    phase(state)
                ));
            }
            WindowEvent::MouseWheel { delta, .. } => match delta {
                MouseScrollDelta::LineDelta(x, y) => say(format_args!("roda linhas {x} {y}")),
                MouseScrollDelta::PixelDelta(p) => say(format_args!("roda pixels {} {}", p.x, p.y)),
            },
            _ => {}
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        if Instant::now() >= self.deadline {
            events.exit();
        } else {
            events.set_control_flow(ControlFlow::WaitUntil(self.deadline));
        }
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.surface = None;
        say(format_args!("fim"));
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    // Fecha sozinha: uma janela esquecida não deve ficar diante da pessoa.
    let mut seconds = 20;
    let (mut fullscreen, mut decorations) = (false, true);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--segundos" => seconds = args.next().ok_or("falta o número de segundos")?.parse()?,
            "--tela-cheia" => fullscreen = true,
            "--sem-moldura" => decorations = false,
            other => return Err(format!("opção desconhecida: {other}").into()),
        }
    }
    let events = EventLoop::new()?;
    let context = softbuffer::Context::new(events.owned_display_handle())?;
    let mut lab = Lab {
        deadline: Instant::now() + Duration::from_secs(seconds),
        fullscreen,
        decorations,
        context,
        surface: None,
        window: None,
        cursor: PhysicalPosition::new(0.0, 0.0),
    };
    events.run_app(&mut lab)?;
    Ok(())
}
