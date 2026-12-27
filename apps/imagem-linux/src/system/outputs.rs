//! Os monitores, como o compositor os descreve: nas unidades do ponteiro.

use kkvm_media::Area;
use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_manager_v1::ZxdgOutputManagerV1;
use wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_v1::{self, ZxdgOutputV1};

use crate::place::Output;

/// Conta quais monitores estão ligados, agora e a cada mudança. Devolve quantos são, ou `None` se não há um
/// compositor que os descreva.
pub(super) fn watch(mut tell: impl FnMut(Vec<Output>) + Send + 'static) -> Option<usize> {
    let connection = Connection::connect_to_env().ok()?;
    let mut queue = connection.new_event_queue();
    connection.display().get_registry(&queue.handle(), ());
    let mut desktop = Desktop::default();
    // Na primeira volta vêm os nomes, e na segunda, a descrição de cada um.
    for _ in 0..2 {
        queue.roundtrip(&mut desktop).ok()?;
        desktop.describe(&queue.handle());
    }
    queue.roundtrip(&mut desktop).ok()?;
    desktop.manager.as_ref()?;
    let outputs = desktop.outputs();
    let count = outputs.len();
    tell(outputs);
    std::thread::spawn(move || {
        // Sem compositor não há mais tela, e o portal também avisa.
        while queue.blocking_dispatch(&mut desktop).is_ok() {
            desktop.describe(&queue.handle());
            if std::mem::take(&mut desktop.changed) {
                tell(desktop.outputs());
            }
        }
    });
    Some(count)
}

#[derive(Default)]
struct Desktop {
    manager: Option<ZxdgOutputManagerV1>,
    monitors: Vec<Monitor>,
    changed: bool,
}

struct Monitor {
    id: u32,
    output: WlOutput,
    logical: Option<ZxdgOutputV1>,
    /// O que já foi dito e ainda não vale.
    position: Option<(i32, i32)>,
    size: Option<(i32, i32)>,
    /// O que vale.
    area: Option<Area>,
}

impl Desktop {
    /// Pede a posição dos monitores novos.
    fn describe(&mut self, queue: &QueueHandle<Self>) {
        let Some(manager) = &self.manager else {
            return;
        };
        for monitor in &mut self.monitors {
            let ask = || manager.get_xdg_output(&monitor.output, queue, monitor.id);
            monitor.logical.get_or_insert_with(ask);
        }
    }

    fn outputs(&self) -> Vec<Output> {
        let place = |monitor: &Monitor| {
            Some(Output {
                id: monitor.id,
                area: monitor.area?,
            })
        };
        self.monitors.iter().filter_map(place).collect()
    }

    fn monitor(&mut self, id: u32) -> Option<&mut Monitor> {
        self.monitors.iter_mut().find(|monitor| monitor.id == id)
    }

    /// O que foi dito de um monitor passa a valer.
    fn settle(&mut self, id: u32) {
        let area = self.monitor(id).and_then(|monitor| {
            let ((x, y), (width, height)) = (monitor.position?, monitor.size?);
            let area = Area {
                x,
                y,
                width: width.try_into().ok()?,
                height: height.try_into().ok()?,
            };
            (monitor.area.replace(area) != Some(area)).then_some(area)
        });
        self.changed |= area.is_some();
    }
}

impl Dispatch<WlRegistry, ()> for Desktop {
    fn event(
        desktop: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        (): &(),
        _: &Connection,
        queue: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } => match interface.as_str() {
                // Da versão 2 em diante, as mudanças de um monitor valem todas de uma vez.
                "wl_output" => desktop.monitors.push(Monitor {
                    id: name,
                    output: registry.bind(name, version.min(2), queue, name),
                    logical: None,
                    position: None,
                    size: None,
                    area: None,
                }),
                "zxdg_output_manager_v1" => {
                    desktop.manager = Some(registry.bind(name, version.min(3), queue, ()));
                }
                _ => {}
            },
            wl_registry::Event::GlobalRemove { name } => {
                let before = desktop.monitors.len();
                desktop.monitors.retain(|monitor| monitor.id != name);
                desktop.changed |= desktop.monitors.len() != before;
            }
            _ => {}
        }
    }
}

impl Dispatch<WlOutput, u32> for Desktop {
    fn event(
        desktop: &mut Self,
        _: &WlOutput,
        event: wl_output::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Done = event {
            desktop.settle(*id);
        }
    }
}

impl Dispatch<ZxdgOutputV1, u32> for Desktop {
    fn event(
        desktop: &mut Self,
        _: &ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(monitor) = desktop.monitor(*id) else {
            return;
        };
        match event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => monitor.position = Some((x, y)),
            zxdg_output_v1::Event::LogicalSize { width, height } => {
                monitor.size = Some((width, height));
            }
            // Só até a versão 2. Depois, quem fecha a mudança é o monitor.
            zxdg_output_v1::Event::Done => desktop.settle(*id),
            _ => {}
        }
    }
}

delegate_noop!(Desktop: ignore ZxdgOutputManagerV1);
