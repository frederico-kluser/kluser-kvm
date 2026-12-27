//! Captura: os eventos crus dizem o que a pessoa fez, os grabs impedem que os aplicativos daqui
//! vejam.
//!
//! São duas conexões. O servidor pode deixar de entregar eventos crus a quem é dono do grab, e
//! devolver o uso local não pode disputar nada com a leitura. Se qualquer uma cair, ou se o
//! processo morrer, o próprio servidor desfaz os grabs e o cursor volta.

use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use kkvm_input_map::{button, from_x11, to_x11};
use kkvm_platform::{
    Capture, CaptureOptions, DeviceError, KeyUsage, Limitation, Phase, Purpose, ScrollUnit, Tap,
    TapState, Verdict,
};
use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    ConnectionExt as _, CreateGCAux, CreateWindowAux, Cursor, EventMask, GrabMode, GrabStatus,
    ModMask, NotifyMode, Rectangle, Window, WindowClass,
};
use x11rb::{COPY_DEPTH_FROM_PARENT, COPY_FROM_PARENT, CURRENT_TIME, NONE};

use super::devices::{Devices, Observer, Origin, Physical};
use super::{Bell, Fault, Link, SHARED, wait};
use crate::consumption::Consumption;
use crate::session;
use crate::worker::Worker;

/// As trocas de terminal virtual (Ctrl+Alt+F1 a F12) são do próprio servidor, mesmo com o teclado
/// preso.
pub(super) const LIMITATIONS: &[Limitation] = &[SHARED, Limitation::SystemShortcuts];

/// Quanto [`Capture::stop`] espera pela soltura da tecla de saída.
const STOP_LIMIT: Duration = Duration::from_secs(2);

pub(crate) struct X11Capture {
    display: String,
    system_bus: Option<String>,
    /// Só responde o que está pressionado, sem disputar eventos com a thread da captura.
    query: Link,
    running: Option<Running>,
}

struct Running {
    hold: Arc<Hold>,
    bell: Arc<Bell>,
    thread: JoinHandle<()>,
    _session: Option<Worker>,
}

impl X11Capture {
    pub(crate) fn open(display: &str, system_bus: Option<&str>) -> Result<Self, DeviceError> {
        let query = Link::open(display)?;
        if !query.raw_input()? {
            return Err(DeviceError::Unsupported);
        }
        Ok(Self {
            display: display.to_owned(),
            system_bus: system_bus.map(str::to_owned),
            query,
            running: None,
        })
    }
}

impl Capture for X11Capture {
    fn start(&mut self, options: CaptureOptions, tap: Arc<dyn Tap>) -> Result<(), DeviceError> {
        self.stop();
        let exit_code = to_x11(options.exit_key).ok_or(DeviceError::Unsupported)?;
        let mut observer = Observer::open(&self.display, &Observer::ALL)?;
        let hold = Arc::new(Hold::acquire(&self.display, exit_code, options.purpose)?);
        // O que aconteceu antes do grab já foi entregue aqui e não pertence à captura.
        observer.link.sync()?;
        observer.drain(&mut |_| {})?;

        let (bell, wake) = Bell::new()?;
        let _session = {
            let (hold, bell) = (Arc::clone(&hold), Arc::clone(&bell));
            // Quem vai desbloquear a tela precisa do teclado já, antes de qualquer aviso.
            session::guard(self.system_bus.as_deref(), move || {
                hold.release();
                bell.leave();
            })?
        };
        let mut session = Session {
            observer,
            hold: Arc::clone(&hold),
            tap,
            consumption: Consumption::default(),
            exit_key: options.exit_key,
            tail: options.purpose == Purpose::Control,
            bell: Arc::clone(&bell),
            stopping_since: None,
        };
        let thread = std::thread::Builder::new()
            .name("kkvm-x11-captura".into())
            .spawn(move || session.run(&wake))
            .map_err(|_| DeviceError::Lost)?;
        self.running = Some(Running {
            hold,
            bell,
            thread,
            _session,
        });
        Ok(())
    }

    fn is_neutral(&mut self) -> bool {
        // Na dúvida, não começa.
        Devices::read(&self.query)
            .and_then(|devices| devices.held(&self.query, Origin::Physical))
            .is_ok_and(|held| held.nothing())
    }

    fn release(&mut self) {
        if let Some(running) = &self.running {
            running.hold.release();
        }
    }

    fn stop(&mut self) {
        if let Some(running) = self.running.take() {
            running.hold.release();
            running.bell.stop();
            let _ = running.thread.join();
        }
    }

    fn limitations(&self) -> Vec<Limitation> {
        LIMITATIONS.to_vec()
    }
}

impl Drop for X11Capture {
    fn drop(&mut self) {
        self.stop();
    }
}

/// O que prende a entrada local. Pode ser desfeito de qualquer thread.
struct Hold {
    link: Link,
    exit_code: u8,
    window: Window,
    holding: AtomicBool,
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.release();
        let _ = self.unreserve();
        // Fechar a conexão bastaria, mas só mais tarde: quem começar em seguida encontraria a tecla
        // de saída ocupada por esta captura.
        let _ = self.link.sync();
    }
}

impl Hold {
    fn acquire(display: &str, exit_code: u8, purpose: Purpose) -> Result<Self, Fault> {
        let link = Link::open(display)?;
        reserve(&link, exit_code)?;
        let mut hold = Self {
            link,
            exit_code,
            window: NONE,
            holding: AtomicBool::new(false),
        };
        if purpose == Purpose::Control {
            hold.grab()?;
        }
        Ok(hold)
    }

    /// Prende teclado e ponteiro, os dois ou nenhum.
    fn grab(&mut self) -> Result<(), Fault> {
        let conn = &self.link.conn;
        let root = self.link.root;
        let at = conn.query_pointer(root)?.reply()?;
        let window = conn.generate_id()?;
        // Um pixel sob o ponteiro, fora do alcance do gerenciador de janelas. Confinado a ele, o
        // ponteiro fica parado, e os eventos crus continuam contando o movimento.
        let attributes = CreateWindowAux::new()
            .override_redirect(1)
            .event_mask(EventMask::STRUCTURE_NOTIFY | EventMask::FOCUS_CHANGE);
        conn.create_window(
            COPY_DEPTH_FROM_PARENT,
            window,
            root,
            at.root_x,
            at.root_y,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            COPY_FROM_PARENT,
            &attributes,
        )?;
        conn.map_window(window)?;
        let cursor = blank_cursor(&self.link)?;
        let keyboard = conn.grab_keyboard(
            false,
            window,
            CURRENT_TIME,
            GrabMode::ASYNC,
            GrabMode::ASYNC,
        )?;
        let pointer = conn.grab_pointer(
            false,
            window,
            EventMask::NO_EVENT,
            GrabMode::ASYNC,
            GrabMode::ASYNC,
            window,
            cursor,
            CURRENT_TIME,
        )?;
        let (keyboard, pointer) = (keyboard.reply()?.status, pointer.reply()?.status);
        for status in [keyboard, pointer] {
            if status != GrabStatus::SUCCESS {
                // Desfeito antes de voltar, e não quando a conexão fechar.
                conn.ungrab_pointer(CURRENT_TIME)?;
                conn.ungrab_keyboard(CURRENT_TIME)?;
                self.link.sync()?;
                return Err(match status {
                    GrabStatus::ALREADY_GRABBED | GrabStatus::FROZEN => Fault::Busy,
                    _ => Fault::Refused,
                });
            }
        }
        self.window = window;
        self.holding.store(true, Ordering::Release);
        Ok(())
    }

    fn holding(&self) -> bool {
        self.holding.load(Ordering::Acquire)
    }

    /// Devolve teclado, ponteiro e cursor. Não espera resposta. Diz se havia o que devolver.
    fn release(&self) -> bool {
        if !self.holding.swap(false, Ordering::AcqRel) {
            return false;
        }
        let conn = &self.link.conn;
        // Sem conexão não há grab: o servidor já devolveu tudo.
        let _ = conn.ungrab_pointer(CURRENT_TIME);
        let _ = conn.ungrab_keyboard(CURRENT_TIME);
        let _ = conn.unmap_window(self.window);
        let _ = conn.flush();
        true
    }

    /// Solta o teclado retido pelo grab passivo da tecla de saída.
    fn yield_keyboard(&self) -> Result<(), Fault> {
        self.link.conn.ungrab_keyboard(CURRENT_TIME)?;
        Ok(self.link.conn.flush()?)
    }

    /// Deixa de reservar a tecla de saída.
    fn unreserve(&self) -> Result<(), Fault> {
        self.link
            .conn
            .ungrab_key(self.exit_code, self.link.root, ModMask::ANY)?;
        Ok(self.link.conn.flush()?)
    }
}

/// Reserva a tecla de saída com qualquer modificador. Serve ao ensaio, que a consome, e à cauda: o
/// servidor continua repetindo uma tecla mantida depois que o teclado é devolvido.
fn reserve(link: &Link, exit_code: u8) -> Result<(), Fault> {
    let grab = |modifiers| {
        link.conn.grab_key(
            false,
            link.root,
            modifiers,
            exit_code,
            GrabMode::ASYNC,
            GrabMode::ASYNC,
        )
    };
    match grab(ModMask::ANY)?.check().map_err(Fault::from) {
        Ok(()) => return Ok(()),
        Err(Fault::Gone) => return Err(Fault::Gone),
        // `ANY` falha por inteiro quando outro programa usa a tecla com algum modificador, como o
        // atalho Ctrl+F8 de alguns desktops. Só a tecla sozinha é indispensável.
        Err(_) => {}
    }
    let mut asked = Vec::new();
    for modifiers in 0..=0xFFu16 {
        asked.push((modifiers, grab(ModMask::from(modifiers))?));
    }
    for (modifiers, cookie) in asked {
        match cookie.check().map_err(Fault::from) {
            Err(Fault::Gone) => return Err(Fault::Gone),
            Err(_) if modifiers == 0 => return Err(Fault::Busy),
            _ => {}
        }
    }
    Ok(())
}

/// Cursor sem nenhum pixel. Vale só durante o grab, então volta sozinho.
fn blank_cursor(link: &Link) -> Result<Cursor, Fault> {
    let conn = &link.conn;
    let (pixmap, context, cursor) = (
        conn.generate_id()?,
        conn.generate_id()?,
        conn.generate_id()?,
    );
    conn.create_pixmap(1, pixmap, link.root, 1, 1)?;
    conn.create_gc(context, pixmap, &CreateGCAux::new().foreground(0))?;
    let all = Rectangle {
        x: 0,
        y: 0,
        width: 1,
        height: 1,
    };
    conn.poly_fill_rectangle(pixmap, context, &[all])?;
    conn.create_cursor(cursor, pixmap, pixmap, 0, 0, 0, 0, 0, 0, 0, 0)?;
    Ok(cursor)
}

/// Uma captura, do início ao fim, na thread que fala com o [`Tap`].
struct Session {
    observer: Observer,
    hold: Arc<Hold>,
    tap: Arc<dyn Tap>,
    consumption: Consumption,
    exit_key: KeyUsage,
    /// Ainda falta liberar a tecla de saída depois de devolver o uso local.
    tail: bool,
    bell: Arc<Bell>,
    stopping_since: Option<Instant>,
}

impl Drop for Session {
    fn drop(&mut self) {
        // Vale também se o destino dos eventos entrar em pânico.
        self.hold.release();
    }
}

impl Session {
    fn run(&mut self, wake: &UnixStream) {
        self.tap.state(TapState::Engaged);
        let end = self.follow(wake);
        self.hold.release();
        if let Err(fault) = end {
            self.tap.state(TapState::Lost(fault.into()));
        }
    }

    fn follow(&mut self, wake: &UnixStream) -> Result<(), Fault> {
        loop {
            self.bell.present()?;
            self.physical_events()?;
            while let Some(event) = self.hold.link.next()? {
                self.own_event(event)?;
            }
            let exit_held = self.observer.key_down(self.hold.exit_code);
            if self.tail && !exit_held && !self.hold.holding() {
                // A próxima pressão da tecla de saída já é uso local.
                self.hold.unreserve()?;
                self.tail = false;
            }
            let mut limit = None;
            if self.bell.stopping() {
                let since = *self.stopping_since.get_or_insert_with(Instant::now);
                let left = STOP_LIMIT.saturating_sub(since.elapsed());
                // Desistir da reserva com a tecla ainda pressionada entregaria as repetições dela
                // aos aplicativos.
                if left.is_zero() || !exit_held {
                    return Ok(());
                }
                limit = Some(left);
            }
            wait([&self.observer.link, &self.hold.link], wake, limit)?;
        }
    }

    fn physical_events(&mut self) -> Result<(), Fault> {
        let Self {
            observer,
            hold,
            tap,
            consumption,
            ..
        } = self;
        observer.drain(&mut |event| {
            if ends(event, hold.exit_code, &**tap, consumption) {
                give_back(hold, &**tap);
            }
        })
    }

    /// Eventos que chegam por sermos donos dos grabs.
    fn own_event(&mut self, event: Event) -> Result<(), Fault> {
        let holding = self.hold.holding();
        match event {
            // Segundo caminho da saída. Uma tecla fabricada por outro programa também encerra: quem
            // usa este computador por um deles não pode ficar trancado para fora.
            Event::KeyPress(key) if holding && key.detail == self.hold.exit_code => {
                // O evento cru da mesma pressão pode estar a caminho pela outra conexão.
                self.observer.link.sync()?;
                self.physical_events()?;
                if self.hold.holding() {
                    self.tap.key(self.exit_key, Phase::Down, Some(false));
                    self.tap.key(self.exit_key, Phase::Up, Some(false));
                    give_back(&self.hold, &*self.tap);
                }
            }
            // A pessoa já digita outra coisa enquanto segura a tecla de saída.
            Event::KeyPress(key) if !holding && key.detail != self.hold.exit_code => {
                self.hold.yield_keyboard()?;
            }
            // O servidor desfez os grabs sem que ninguém daqui pedisse.
            Event::FocusOut(focus) if holding && focus.mode == NotifyMode::UNGRAB => {
                return Err(Fault::Gone);
            }
            Event::UnmapNotify(_) | Event::DestroyNotify(_) if holding => return Err(Fault::Gone),
            _ => {}
        }
        Ok(())
    }
}

fn give_back(hold: &Hold, tap: &dyn Tap) {
    if hold.release() {
        tap.state(TapState::Disengaged);
    }
}

/// Entrega um evento físico. Verdadeiro quando ele devolve o uso local.
fn ends(event: Physical, exit_code: u8, tap: &dyn Tap, consumption: &mut Consumption) -> bool {
    let is_exit = matches!(event, Physical::Key { code, .. } if code == exit_code);
    let (verdict, released) = match event {
        Physical::Key {
            code,
            phase,
            repeat,
        } => {
            let verdict = match from_x11(code) {
                Some(key) => tap.key(key, phase, Some(repeat)),
                None if phase == Phase::Down => tap.unmapped(),
                None => Verdict::Swallow,
            };
            (verdict, phase == Phase::Up)
        }
        Physical::Button { code, phase } => {
            let verdict = match button::from_x11(code) {
                Some(button) => tap.button(button, phase),
                None if phase == Phase::Down => tap.unmapped(),
                None => Verdict::Swallow,
            };
            (verdict, phase == Phase::Up)
        }
        Physical::Motion { dx, dy } => (tap.motion(dx, dy), false),
        Physical::Scroll { dx, dy } => (tap.scroll(dx, dy, ScrollUnit::Notch120), false),
    };
    // A soltura de algo pressionado antes da captura é recusada sem que isso encerre nada.
    !released && (is_exit || consumption.over(verdict))
}
