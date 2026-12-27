//! Captura: os eventos crus dizem o que a pessoa fez, os grabs impedem que os aplicativos daqui
//! vejam.
//!
//! São duas conexões. O servidor pode deixar de entregar eventos crus a quem é dono do grab, e
//! devolver o uso local não pode disputar nada com a leitura. Se qualquer uma cair, ou se o
//! processo morrer, o próprio servidor desfaz os grabs e o cursor volta.

use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use kkvm_input_map::{button, from_x11, to_x11};
use kkvm_platform::{
    Capture, CaptureOptions, DeviceError, KeyUsage, Limitation, Phase, Purpose, ScrollUnit, Tap,
    TapState, Verdict,
};
use x11rb::connection::Connection as _;
use x11rb::cookie::VoidCookie;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    ChangeWindowAttributesAux, ConnectionExt as _, CreateGCAux, CreateWindowAux, Cursor, EventMask,
    GrabMode, GrabStatus, ModMask, NotifyMode, Rectangle, Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::{COPY_DEPTH_FROM_PARENT, COPY_FROM_PARENT, CURRENT_TIME, NONE};

use super::devices::{Devices, Observer, Origin, Physical};
use super::{Bell, Fault, Link, SHARED, wait};
use crate::consumption::Consumption;
use crate::session;
use crate::worker::Worker;

/// As trocas de terminal virtual (Ctrl+Alt+F1 a F12) são do próprio servidor, mesmo com o teclado
/// preso.
pub(super) const LIMITATIONS: &[Limitation] = &[SHARED, Limitation::SystemShortcuts];

/// Quanto [`Capture::stop`] espera pela soltura das teclas reservadas.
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
        observer.drain(&mut |event| hold.track(event))?;

        let (bell, wake) = Bell::new()?;
        let _session = {
            let (hold, bell) = (Arc::clone(&hold), Arc::clone(&bell));
            // Quem vai desbloquear a tela precisa do teclado já, antes de qualquer aviso.
            session::guard(self.system_bus.as_deref(), move || {
                hold.surrender();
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
    /// Teclas físicas que estão pressionadas com a entrada presa, fora a de saída. Depois da
    /// devolução, são as que ficaram reservadas.
    kept: Mutex<Vec<u8>>,
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.release();
        let _ = self.unreserve(self.exit_code);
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
            kept: Mutex::default(),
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
        // Se a tela encolher e deixar a nossa janela de fora, o servidor desfaz só o grab do ponteiro,
        // assim que qualquer outra janela mudar de lugar.
        let changes = ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY);
        conn.change_window_attributes(root, &changes)?;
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
    ///
    /// O servidor continua repetindo uma tecla mantida, agora para quem tem o foco, que nunca a viu
    /// descer. Por isso ela é reservada antes. Uma reserva recusada não impede a devolução.
    fn release(&self) -> bool {
        let kept = self.kept();
        if !self.holding.swap(false, Ordering::AcqRel) {
            return false;
        }
        let conn = &self.link.conn;
        // Sem conexão não há grab: o servidor já devolveu tudo.
        let _ = conn.ungrab_pointer(CURRENT_TIME);
        for code in &*kept {
            let _ = self.keep_from_repeating(*code);
        }
        let _ = conn.ungrab_keyboard(CURRENT_TIME);
        let _ = conn.unmap_window(self.window);
        let _ = conn.flush();
        true
    }

    /// Devolve tudo, até as reservas. Um bloqueador de tela desiste depois de poucas tentativas de
    /// tomar o teclado, e cada repetição de uma tecla reservada o prende de novo.
    fn surrender(&self) {
        for code in self.kept().drain(..) {
            let _ = self.unreserve(code);
        }
        let _ = self.unreserve(self.exit_code);
        if !self.release() {
            let _ = self.yield_keyboard();
        }
    }

    fn kept(&self) -> MutexGuard<'_, Vec<u8>> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Se o servidor só entrega esta tecla a nós, ou se vai ser assim depois da devolução.
    fn keeps(&self, code: u8) -> bool {
        code == self.exit_code || self.kept().contains(&code)
    }

    /// Acompanha as teclas físicas. Uma reservada volta a ser local quando sobe.
    fn track(&self, event: Physical) {
        let Physical::Key { code, phase, .. } = event else {
            return;
        };
        // Com a trava, porque a devolução pode estar acontecendo em outra thread.
        let mut kept = self.kept();
        let known = kept.iter().position(|kept| *kept == code);
        match (phase, known) {
            (Phase::Down, None) if self.holding() && code != self.exit_code => kept.push(code),
            (Phase::Up, Some(index)) => {
                kept.swap_remove(index);
                if !self.holding() {
                    // Sem conexão não há reserva.
                    let _ = self.unreserve(code);
                }
            }
            _ => {}
        }
    }

    /// Reserva uma tecla mantida que a devolução não conhecia.
    fn keep(&self, code: u8) -> Result<(), Fault> {
        self.kept().push(code);
        self.keep_from_repeating(code)?;
        Ok(self.link.conn.flush()?)
    }

    /// Reserva uma tecla, sem esperar resposta. São pedidos separados porque `ANY` falha por inteiro
    /// se outro programa já usa a tecla com algum modificador, e atalhos com letras e setas são comuns.
    fn keep_from_repeating(&self, code: u8) -> Result<(), Fault> {
        for modifiers in EACH_MODIFIERS {
            grab_key(&self.link, code, modifiers.into())?;
        }
        Ok(())
    }

    /// Solta o teclado retido pelo grab passivo de uma tecla reservada.
    fn yield_keyboard(&self) -> Result<(), Fault> {
        self.link.conn.ungrab_keyboard(CURRENT_TIME)?;
        Ok(self.link.conn.flush()?)
    }

    /// Deixa de reservar uma tecla.
    fn unreserve(&self, code: u8) -> Result<(), Fault> {
        self.link
            .conn
            .ungrab_key(code, self.link.root, ModMask::ANY)?;
        Ok(self.link.conn.flush()?)
    }
}

/// Todas as combinações de modificadores.
const EACH_MODIFIERS: std::ops::RangeInclusive<u16> = 0..=0xFF;

/// Pede que o servidor entregue só a nós esta tecla com estes modificadores.
fn grab_key(
    link: &Link,
    code: u8,
    modifiers: ModMask,
) -> Result<VoidCookie<'_, RustConnection>, Fault> {
    let (root, mode) = (link.root, GrabMode::ASYNC);
    let asked = link.conn.grab_key(false, root, modifiers, code, mode, mode);
    Ok(asked?)
}

/// Reserva a tecla de saída com qualquer modificador. Serve ao ensaio, que a consome, e à cauda: o
/// servidor continua repetindo uma tecla mantida depois que o teclado é devolvido.
fn reserve(link: &Link, exit_code: u8) -> Result<(), Fault> {
    let grab = |modifiers| grab_key(link, exit_code, modifiers);
    match grab(ModMask::ANY)?.check().map_err(Fault::from) {
        Ok(()) => return Ok(()),
        Err(Fault::Gone) => return Err(Fault::Gone),
        // `ANY` falha por inteiro quando outro programa usa a tecla com algum modificador, como o
        // atalho Ctrl+F8 de alguns desktops. Só a tecla sozinha é indispensável.
        Err(_) => {}
    }
    let mut asked = Vec::new();
    for modifiers in EACH_MODIFIERS {
        asked.push((modifiers, grab(modifiers.into())?));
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
        if let Err(fault) = self.follow(wake) {
            match fault {
                // Já foi devolvido por quem avisou, menos o que esta thread reservou no mesmo instante.
                Fault::Away => self.hold.surrender(),
                _ => _ = self.hold.release(),
            }
            self.tap.state(TapState::Lost(fault.into()));
            // Falta a cauda das teclas mantidas. Sem conexão ou sem sessão, volta na hora.
            let _ = self.follow(wake);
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
                self.hold.unreserve(self.hold.exit_code)?;
                self.tail = false;
            }
            let mut limit = None;
            if self.bell.stopping() {
                let since = *self.stopping_since.get_or_insert_with(Instant::now);
                let left = STOP_LIMIT.saturating_sub(since.elapsed());
                // Desistir de uma reserva com a tecla ainda pressionada entregaria as repetições dela
                // aos aplicativos.
                let reserved = exit_held || !self.hold.kept().is_empty();
                if left.is_zero() || !reserved {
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
            // Antes de entregar, porque a devolução pode acontecer ali mesmo.
            hold.track(event);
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
            Event::KeyPress(key) if !holding && !self.hold.keeps(key.detail) => {
                if key.event == self.hold.window {
                    // Desceu com o teclado ainda preso, e outra thread o devolveu antes de isso ser
                    // lido. Se continua pressionada, vai repetir.
                    self.observer.link.sync()?;
                    self.physical_events()?;
                    if self.observer.key_down(key.detail) {
                        self.hold.keep(key.detail)?;
                    }
                } else {
                    // A pessoa já digita outra coisa enquanto segura uma tecla reservada.
                    self.hold.yield_keyboard()?;
                }
            }
            // O servidor desfez os grabs sem que ninguém daqui pedisse.
            Event::FocusOut(focus) if holding && focus.mode == NotifyMode::UNGRAB => {
                return Err(Fault::Gone);
            }
            Event::UnmapNotify(_) | Event::DestroyNotify(_) if holding => return Err(Fault::Gone),
            // A tela mudou de tamanho, e o ponteiro pode deixar de estar preso sem outro aviso.
            Event::ConfigureNotify(changed) if holding && changed.window == self.hold.link.root => {
                return Err(Fault::Gone);
            }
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
