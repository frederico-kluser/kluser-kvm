//! Dispositivos físicos, separados dos que o XTEST fabrica.

use kkvm_platform::Phase;
use kkvm_wire::{SUBPIXEL, WHEEL_NOTCH};
use x11rb::protocol::xinput::{
    ChangeReason, ConnectionExt as _, DeviceClassData, DeviceId, DeviceType, EventMask, Fp3232,
    InputStateData, PointerEventFlags, ScrollType, ValuatorMode, XIDeviceInfo, XIEventMask,
    XIGetPropertyItems,
};
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};
use x11rb::protocol::{Event, xinput};

use super::{Fault, Link};
use crate::axes::{Axes, Axis, Wheel};
use crate::pressed::Pressed;
use crate::units::Fraction;

struct Device {
    id: DeviceId,
    axes: Axes,
}

/// De quem é a entrada.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Origin {
    /// Da pessoa, em um teclado ou mouse de verdade.
    Physical,
    /// De um programa, pelo XTEST.
    Synthetic,
}

/// Dispositivos ligados ao teclado e ao ponteiro da sessão.
#[derive(Default)]
pub(crate) struct Devices {
    physical: Vec<Device>,
    synthetic: Vec<DeviceId>,
}

impl Devices {
    pub(crate) fn read(link: &Link) -> Result<Self, Fault> {
        let conn = &link.conn;
        let marker = conn.intern_atom(false, b"XTEST Device")?.reply()?.atom;
        let infos = conn
            .xinput_xi_query_device(xinput::Device::ALL)?
            .reply()?
            .infos;
        let slaves = infos.into_iter().filter(|info| {
            matches!(
                info.type_,
                DeviceType::SLAVE_POINTER | DeviceType::SLAVE_KEYBOARD
            )
        });
        let mut asked = Vec::new();
        for info in slaves {
            let property = conn.xinput_xi_get_property(
                info.deviceid,
                false,
                marker,
                AtomEnum::ANY.into(),
                0,
                1,
            )?;
            asked.push((info, property));
        }
        let mut devices = Self::default();
        for (info, property) in asked {
            // O dispositivo pode ter sumido entre as duas perguntas.
            let property = match property.reply().map_err(Fault::from) {
                Ok(reply) => reply.items,
                Err(Fault::Gone) => return Err(Fault::Gone),
                Err(_) => continue,
            };
            if matches!(&property, XIGetPropertyItems::Data8(v) if v.first() == Some(&1)) {
                devices.synthetic.push(info.deviceid);
            } else {
                devices.physical.push(Device {
                    id: info.deviceid,
                    axes: axes(&info),
                });
            }
        }
        Ok(devices)
    }

    /// Teclas e botões pressionados nos dispositivos de uma origem.
    pub(crate) fn held(&self, link: &Link, origin: Origin) -> Result<Held, Fault> {
        let ids: Vec<DeviceId> = match origin {
            Origin::Physical => self.physical.iter().map(|device| device.id).collect(),
            Origin::Synthetic => self.synthetic.clone(),
        };
        let mut asked = Vec::new();
        for id in ids.into_iter().filter_map(|id| u8::try_from(id).ok()) {
            asked.push(link.conn.xinput_query_device_state(id)?);
        }
        let mut held = Held::default();
        for state in asked {
            let classes = match state.reply().map_err(Fault::from) {
                Ok(reply) => reply.classes,
                Err(Fault::Gone) => return Err(Fault::Gone),
                Err(_) => continue,
            };
            for class in classes {
                let (all, bits) = match &class.data {
                    InputStateData::Key(state) => (&mut held.keys, &state.keys),
                    InputStateData::Button(state) => (&mut held.buttons, &state.buttons),
                    _ => continue,
                };
                for (all, bits) in all.iter_mut().zip(bits) {
                    *all |= bits;
                }
            }
        }
        Ok(held)
    }

    fn find(&self, id: DeviceId) -> Option<usize> {
        self.physical.iter().position(|device| device.id == id)
    }

    /// Um dispositivo recém-ligado pode falar antes do aviso de mudança: na dúvida, pergunta.
    fn is_physical(&mut self, link: &Link, id: DeviceId) -> Result<bool, Fault> {
        if self.synthetic.contains(&id) {
            return Ok(false);
        }
        if self.find(id).is_none() {
            *self = Self::read(link)?;
        }
        Ok(self.find(id).is_some())
    }
}

/// O que está pressionado, um bit por código.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Held {
    keys: [u8; 32],
    buttons: [u8; 32],
}

impl Held {
    pub(crate) fn key(&self, code: u8) -> bool {
        self.keys[usize::from(code / 8)] >> (code % 8) & 1 == 1
    }

    /// Esquece a tecla e diz se ela estava pressionada.
    pub(crate) fn take_key(&mut self, code: u8) -> bool {
        take(&mut self.keys, code)
    }

    /// O mesmo, para um botão.
    pub(crate) fn take_button(&mut self, code: u8) -> bool {
        take(&mut self.buttons, code)
    }

    pub(crate) fn nothing(&self) -> bool {
        *self == Self::default()
    }
}

fn take(bits: &mut [u8; 32], code: u8) -> bool {
    let (byte, bit) = (&mut bits[usize::from(code / 8)], 1 << (code % 8));
    let held = *byte & bit != 0;
    *byte &= !bit;
    held
}

fn decimal(value: Fp3232) -> f64 {
    f64::from(value.integral) + f64::from(value.frac) / 4_294_967_296.0
}

fn axes(info: &XIDeviceInfo) -> Axes {
    let mut axes = Axes::default();
    for class in &info.classes {
        match &class.data {
            DeviceClassData::Valuator(v) => {
                if let Some(axis) = axes.position.get_mut(usize::from(v.number)) {
                    *axis = Some(if v.mode == ValuatorMode::ABSOLUTE {
                        Axis::Absolute {
                            min: decimal(v.min),
                            max: decimal(v.max),
                            last: decimal(v.value),
                        }
                    } else {
                        Axis::Relative
                    });
                }
            }
            DeviceClassData::Scroll(s) => {
                let at = usize::from(s.scroll_type == ScrollType::VERTICAL);
                axes.wheel[at] = Some(Wheel {
                    number: s.number,
                    increment: decimal(s.increment),
                });
            }
            _ => {}
        }
    }
    axes
}

/// O que aconteceu em um dispositivo físico. Teclas e botões vêm no código do servidor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Physical {
    Key {
        code: u8,
        phase: Phase,
        repeat: bool,
    },
    Button {
        code: u8,
        phase: Phase,
    },
    /// Em 1/256 de pixel.
    Motion {
        dx: i32,
        dy: i32,
    },
    /// Em 1/120 de entalhe, positivo para a direita e para cima.
    Scroll {
        dx: i32,
        dy: i32,
    },
}

/// Lê os eventos crus da sessão. Eles chegam sem importar quem tem o foco ou prende a entrada, e a
/// repetição automática não aparece neles: o servidor a fabrica depois.
pub(crate) struct Observer {
    pub(crate) link: Link,
    devices: Devices,
    keys: Pressed,
    buttons: Pressed,
    motion: [Fraction; 2],
    wheel: [Fraction; 2],
    screen: [f64; 2],
}

impl Observer {
    /// Teclas.
    pub(crate) const KEYS: [XIEventMask; 2] =
        [XIEventMask::RAW_KEY_PRESS, XIEventMask::RAW_KEY_RELEASE];
    /// Teclas, botões e movimento.
    pub(crate) const ALL: [XIEventMask; 5] = [
        XIEventMask::RAW_KEY_PRESS,
        XIEventMask::RAW_KEY_RELEASE,
        XIEventMask::RAW_BUTTON_PRESS,
        XIEventMask::RAW_BUTTON_RELEASE,
        XIEventMask::RAW_MOTION,
    ];

    pub(crate) fn open(display: &str, events: &[XIEventMask]) -> Result<Self, Fault> {
        let link = Link::open(display)?;
        if !link.raw_input()? {
            return Err(Fault::Refused);
        }
        let changes = XIEventMask::HIERARCHY | XIEventMask::DEVICE_CHANGED;
        let events = events
            .iter()
            .fold(XIEventMask::from(0u32), |all, event| all | *event);
        link.conn
            .xinput_xi_select_events(
                link.root,
                &[
                    EventMask {
                        deviceid: xinput::Device::ALL.into(),
                        mask: vec![changes],
                    },
                    // Uma vez por evento: o mesmo evento também é gerado para o dispositivo de origem.
                    EventMask {
                        deviceid: xinput::Device::ALL_MASTER.into(),
                        mask: vec![events],
                    },
                ],
            )?
            .check()?;
        let size = link.conn.get_geometry(link.root)?.reply()?;
        Ok(Self {
            devices: Devices::read(&link)?,
            link,
            keys: Pressed::default(),
            buttons: Pressed::default(),
            motion: Default::default(),
            wheel: Default::default(),
            screen: [size.width.into(), size.height.into()],
        })
    }

    /// Se a tecla está pressionada em algum dispositivo físico, pelo que já foi lido.
    pub(crate) fn key_down(&self, code: u8) -> bool {
        self.keys.contains(code.into())
    }

    /// Entrega tudo o que já chegou.
    pub(crate) fn drain(&mut self, sink: &mut dyn FnMut(Physical)) -> Result<(), Fault> {
        while let Some(event) = self.link.next()? {
            self.read(event, sink)?;
        }
        Ok(())
    }

    fn read(&mut self, event: Event, sink: &mut dyn FnMut(Physical)) -> Result<(), Fault> {
        match event {
            Event::XinputHierarchy(_) => self.devices = Devices::read(&self.link)?,
            // A outra razão é só a pessoa alternando entre dispositivos já conhecidos.
            Event::XinputDeviceChanged(e) if e.reason == ChangeReason::DEVICE_CHANGE => {
                self.devices = Devices::read(&self.link)?;
            }
            Event::XinputRawKeyPress(e) => {
                if let (true, Ok(code)) = (self.is_physical(e.sourceid)?, u8::try_from(e.detail)) {
                    let repeat = !self.keys.down(e.sourceid, e.detail);
                    sink(Physical::Key {
                        code,
                        phase: Phase::Down,
                        repeat,
                    });
                }
            }
            Event::XinputRawKeyRelease(e) => {
                let is_physical = || self.devices.is_physical(&self.link, e.sourceid);
                if let Ok(code) = u8::try_from(e.detail)
                    && self.keys.up(e.sourceid, e.detail, is_physical)?
                {
                    sink(Physical::Key {
                        code,
                        phase: Phase::Up,
                        repeat: false,
                    });
                }
            }
            Event::XinputRawButtonPress(e) => {
                // A versão em botões de uma rolagem que já veio pelo eixo.
                let emulated = u32::from(e.flags & PointerEventFlags::POINTER_EMULATED) != 0;
                if emulated || !self.is_physical(e.sourceid)? {
                    return Ok(());
                }
                let notch = WHEEL_NOTCH;
                match e.detail {
                    4 => sink(Physical::Scroll { dx: 0, dy: notch }),
                    5 => sink(Physical::Scroll { dx: 0, dy: -notch }),
                    6 => sink(Physical::Scroll { dx: -notch, dy: 0 }),
                    7 => sink(Physical::Scroll { dx: notch, dy: 0 }),
                    detail => {
                        if let Ok(code) = u8::try_from(detail)
                            && self.buttons.down(e.sourceid, detail)
                        {
                            sink(Physical::Button {
                                code,
                                phase: Phase::Down,
                            });
                        }
                    }
                }
            }
            Event::XinputRawButtonRelease(e) => {
                let is_physical = || self.devices.is_physical(&self.link, e.sourceid);
                if !matches!(e.detail, 4..=7)
                    && let Ok(code) = u8::try_from(e.detail)
                    && self.buttons.up(e.sourceid, e.detail, is_physical)?
                {
                    sink(Physical::Button {
                        code,
                        phase: Phase::Up,
                    });
                }
            }
            Event::XinputRawMotion(e) => {
                if !self.is_physical(e.sourceid)? {
                    return Ok(());
                }
                let Some(device) = self.devices.find(e.sourceid) else {
                    return Ok(());
                };
                // `axisvalues` já traz a aceleração configurada pela pessoa.
                let values = e.axisvalues.iter().copied().map(decimal);
                let screen = self.screen;
                let moved =
                    self.devices.physical[device]
                        .axes
                        .read(&e.valuator_mask, values, screen);
                let subpixel = SUBPIXEL as f64;
                let dx = self.motion[0].take(moved.pointer[0] * subpixel);
                let dy = self.motion[1].take(moved.pointer[1] * subpixel);
                if (dx, dy) != (0, 0) {
                    sink(Physical::Motion { dx, dy });
                }
                let notch = f64::from(WHEEL_NOTCH);
                let dx = self.wheel[0].take(moved.notches[0] * notch);
                let dy = self.wheel[1].take(moved.notches[1] * notch);
                if (dx, dy) != (0, 0) {
                    sink(Physical::Scroll { dx, dy });
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn is_physical(&mut self, id: DeviceId) -> Result<bool, Fault> {
        self.devices.is_physical(&self.link, id)
    }
}
