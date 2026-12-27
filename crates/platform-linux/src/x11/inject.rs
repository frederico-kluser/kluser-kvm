//! Aplicação de entrada pelo XTEST.
//!
//! O servidor guarda o que cada teclado segura, mas a sessão tem um estado só: a primeira soltura,
//! venha de onde vier, solta a tecla para todos. Por isso nada é solto enquanto a pessoa daqui
//! segura a mesma tecla. O que fica pressionado no XTEST sobrevive a este processo, e só outra
//! soltura pelo XTEST o desfaz.

use kkvm_input_map::{button, to_x11};
use kkvm_platform::{
    DeviceError, InjectError, Injector, KeyUsage, Limitation, Monitor, Phase, RepeatOwner,
    ScrollUnit, denormalize, order_monitors,
};
use kkvm_wire::{SUBPIXEL, WHEEL_NOTCH};
use x11rb::CURRENT_TIME;
use x11rb::connection::Connection as _;
use x11rb::cookie::VoidCookie;
use x11rb::protocol::Event;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xinput::{ConnectionExt as _, Device, EventMask, XIEventMask};
use x11rb::protocol::xproto::{
    BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, ConnectionExt as _, KEY_PRESS_EVENT,
    KEY_RELEASE_EVENT, MOTION_NOTIFY_EVENT,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

use super::devices::{Devices, Held, Origin};
use super::{Fault, Link, SHARED};
use crate::units::Steps;

pub(super) const LIMITATIONS: &[Limitation] = &[SHARED];

/// O XTEST só rola por entalhes inteiros. Um entalhe costuma rolar três linhas de texto, cerca de
/// 50 pixels.
const PIXELS_PER_NOTCH: i64 = 50;

/// Botões de rolagem no sentido negativo e no positivo.
const WHEEL_X: [u8; 2] = [6, 7];
const WHEEL_Y: [u8; 2] = [5, 4];

pub(crate) struct X11Injector {
    link: Link,
    /// Vazio quando o servidor não informa o estado de cada dispositivo.
    devices: Option<Devices>,
    /// O que outra execução deixou pressionado no XTEST. O servidor ignoraria uma nova descida.
    stale: Held,
    /// O servidor recusou algo que não foi conferido, desde o último [`Injector::flush`].
    rejected: bool,
    keys: Vec<u8>,
    buttons: Vec<u8>,
    motion: [Steps; 2],
    /// Um acumulador por unidade e por eixo.
    wheel: [[Steps; 2]; 2],
    monitors: Vec<Monitor>,
}

impl X11Injector {
    pub(crate) fn open(display: &str) -> Result<Self, DeviceError> {
        let link = Link::open(display)?;
        if !link.fake_input()? {
            return Err(DeviceError::Unsupported);
        }
        let devices = if link.raw_input()? {
            link.conn
                .xinput_xi_select_events(
                    link.root,
                    &[EventMask {
                        deviceid: Device::ALL.into(),
                        mask: vec![XIEventMask::HIERARCHY],
                    }],
                )
                .map_err(Fault::from)?;
            Some(Devices::read(&link)?)
        } else {
            None
        };
        let stale = match &devices {
            Some(devices) => devices.held(&link, Origin::Synthetic)?,
            None => Held::default(),
        };
        Ok(Self {
            link,
            devices,
            stale,
            rejected: false,
            keys: Vec::new(),
            buttons: Vec::new(),
            motion: Default::default(),
            wheel: Default::default(),
            monitors: Vec::new(),
        })
    }

    /// Pede sem esperar. Uma recusa que ninguém confere aparece em [`Injector::flush`].
    fn fake(
        &self,
        kind: u8,
        detail: u8,
        x: i16,
        y: i16,
    ) -> Result<VoidCookie<'_, RustConnection>, Fault> {
        let Link { conn, root } = &self.link;
        Ok(conn.xtest_fake_input(kind, detail, CURRENT_TIME, *root, x, y, 0)?)
    }

    /// Solta e espera a resposta. Quem chama esquece a tecla assim que a soltura dá certo: uma
    /// recusa que chegasse depois a deixaria presa.
    fn lift(&self, kind: u8, detail: u8) -> Result<(), Fault> {
        Ok(self.fake(kind, detail, 0, 0)?.check()?)
    }

    fn send(&self) -> Result<(), Fault> {
        Ok(self.link.conn.flush()?)
    }

    fn click(&self, button: u8, times: u64) -> Result<(), Fault> {
        for _ in 0..times {
            self.fake(BUTTON_PRESS_EVENT, button, 0, 0)?;
            self.fake(BUTTON_RELEASE_EVENT, button, 0, 0)?;
        }
        Ok(())
    }

    fn read_monitors(&self) -> Result<Vec<Monitor>, Fault> {
        let place = |x: i16, y: i16, width: u16, height: u16, primary| Monitor {
            index: 0,
            x: x.into(),
            y: y.into(),
            width: width.into(),
            height: height.into(),
            // O X11 trabalha em pixels; a escala é escolha de cada aplicativo.
            scale_milli: 1_000,
            primary,
        };
        let asked = self.link.conn.randr_get_monitors(self.link.root, true);
        match asked
            .map_err(Fault::from)
            .and_then(|cookie| Ok(cookie.reply()?))
        {
            Ok(reply) if !reply.monitors.is_empty() => Ok(reply
                .monitors
                .iter()
                .map(|m| place(m.x, m.y, m.width, m.height, m.primary))
                .collect()),
            Err(Fault::Gone) => Err(Fault::Gone),
            // Sem RandR 1.5, a tela inteira conta como um monitor.
            _ => {
                let all = self.link.conn.get_geometry(self.link.root)?.reply()?;
                Ok(vec![place(0, 0, all.width, all.height, true)])
            }
        }
    }

    /// Solta o que ficou pressionado por aqui, menos o que a pessoa também segura: a tecla dela
    /// sobe para a sessão inteira quando ela soltar.
    fn release_all(&mut self) -> Result<(), Fault> {
        let local = self.local()?.unwrap_or_default();
        for button in std::mem::take(&mut self.buttons) {
            self.fake(BUTTON_RELEASE_EVENT, button, 0, 0)?;
        }
        while let Some(code) = self.keys.pop() {
            if !local.key(code) {
                self.fake(KEY_RELEASE_EVENT, code, 0, 0)?;
            }
        }
        self.link.sync()
    }

    /// O que a pessoa segura agora, ou nada quando o servidor não informa.
    fn local(&mut self) -> Result<Option<Held>, Fault> {
        self.settle()?;
        match &self.devices {
            Some(devices) => Ok(Some(devices.held(&self.link, Origin::Physical)?)),
            None => Ok(None),
        }
    }

    /// Recolhe recusas e mudanças de dispositivo que chegaram depois dos pedidos.
    fn settle(&mut self) -> Result<(), Fault> {
        while let Some(event) = self.link.next()? {
            match event {
                Event::Error(_) => self.rejected = true,
                Event::XinputHierarchy(_) => self.devices = Some(Devices::read(&self.link)?),
                _ => {}
            }
        }
        Ok(())
    }
}

impl Injector for X11Injector {
    fn repeat(&self) -> RepeatOwner {
        RepeatOwner::System
    }

    fn key(&mut self, key: KeyUsage, phase: Phase, _: bool) -> Result<(), InjectError> {
        let range = self.link.conn.setup();
        let code = to_x11(key)
            .filter(|code| (range.min_keycode..=range.max_keycode).contains(code))
            .ok_or(InjectError::Unmapped)?;
        if phase == Phase::Up {
            self.lift(KEY_RELEASE_EVENT, code)?;
            self.stale.take_key(code);
            self.keys.retain(|held| *held != code);
            return Ok(());
        }
        if self.stale.take_key(code) {
            self.fake(KEY_RELEASE_EVENT, code, 0, 0)?;
        }
        if !self.keys.contains(&code) {
            self.keys.push(code);
        }
        self.fake(KEY_PRESS_EVENT, code, 0, 0)?;
        Ok(self.send()?)
    }

    fn button(&mut self, button: u8, phase: Phase) -> Result<(), InjectError> {
        let code = button::to_x11(button).ok_or(InjectError::Unmapped)?;
        if phase == Phase::Up {
            self.lift(BUTTON_RELEASE_EVENT, code)?;
            self.stale.take_button(code);
            self.buttons.retain(|held| *held != code);
            return Ok(());
        }
        if self.stale.take_button(code) {
            self.fake(BUTTON_RELEASE_EVENT, code, 0, 0)?;
        }
        if !self.buttons.contains(&code) {
            self.buttons.push(code);
        }
        self.fake(BUTTON_PRESS_EVENT, code, 0, 0)?;
        Ok(self.send()?)
    }

    fn move_by(&mut self, dx: i64, dy: i64) -> Result<(), InjectError> {
        // Um pedido leva 16 bits por eixo, mais que qualquer tela. O que passa disso é esquecido: o
        // ponteiro já parou na borda.
        let limit = i64::from(i16::MAX);
        let pixels = |left: &mut Steps, amount| {
            let whole = left.take(amount, SUBPIXEL);
            whole.clamp(-limit, limit) as i16
        };
        let [x, y] = &mut self.motion;
        let (dx, dy) = (pixels(x, dx), pixels(y, dy));
        if (dx, dy) != (0, 0) {
            self.fake(MOTION_NOTIFY_EVENT, 1, dx, dy)?;
        }
        Ok(self.send()?)
    }

    fn move_to(&mut self, monitor: u8, x: u32, y: u32) -> Result<(), InjectError> {
        if self.monitors.is_empty() {
            self.monitors();
        }
        let target = self
            .monitors
            .get(usize::from(monitor))
            .ok_or(InjectError::Rejected)?;
        let (x, y) = denormalize(target, x, y);
        self.motion = Default::default();
        self.fake(MOTION_NOTIFY_EVENT, 0, x.round() as i16, y.round() as i16)?;
        Ok(self.send()?)
    }

    fn scroll(&mut self, dx: i32, dy: i32, unit: ScrollUnit) -> Result<(), InjectError> {
        let (rest, notch) = match unit {
            ScrollUnit::Notch120 => (0, i64::from(WHEEL_NOTCH)),
            ScrollUnit::Subpixel => (1, PIXELS_PER_NOTCH * SUBPIXEL),
        };
        for (axis, amount, buttons) in [(0, dx, WHEEL_X), (1, dy, WHEEL_Y)] {
            let notches = self.wheel[rest][axis].take(amount.into(), notch);
            let button = buttons[usize::from(notches > 0)];
            self.click(button, notches.unsigned_abs())?;
        }
        Ok(self.send()?)
    }

    fn flush(&mut self) -> Result<(), InjectError> {
        self.send()?;
        self.settle()?;
        if std::mem::take(&mut self.rejected) {
            return Err(InjectError::Rejected);
        }
        Ok(())
    }

    fn held_locally(&mut self, key: KeyUsage) -> Option<bool> {
        let code = to_x11(key)?;
        Some(self.local().ok()??.key(code))
    }

    fn monitors(&mut self) -> Vec<Monitor> {
        self.monitors = order_monitors(self.read_monitors().unwrap_or_default());
        self.monitors.clone()
    }

    fn limitations(&self) -> Vec<Limitation> {
        let mut limitations = LIMITATIONS.to_vec();
        if self.devices.is_none() {
            limitations.push(Limitation::LocalStateUnknown);
        }
        limitations
    }
}

impl Drop for X11Injector {
    fn drop(&mut self) {
        let _ = self.release_all();
    }
}
