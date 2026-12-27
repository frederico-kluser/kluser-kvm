//! O nó do PipeWire que o portal entregou.

use std::os::fd::AsRawFd;
use std::sync::{Arc, OnceLock, mpsc};
use std::time::{Duration, Instant};

use gst::glib;
use gst::prelude::*;

use super::Choice;

/// Quando o portal responde, o nó já existe. O prazo é só para a notícia dele chegar.
const PATIENCE: Duration = Duration::from_secs(3);

/// O nó escolhido, vigiado enquanto isto existir.
pub(super) struct Node {
    /// Número que o PipeWire nunca dá a outro.
    pub(super) serial: u64,
    _watch: Watch,
}

struct Watch(gst::DeviceProvider);

impl Drop for Watch {
    fn drop(&mut self) {
        self.0.stop();
    }
}

impl Node {
    /// Acha o que a pessoa escolheu e chama `gone` quando ele sumir. `None` se ele já não existe.
    pub(super) fn find(choice: &Choice, gone: impl Fn() + Send + Sync + 'static) -> Option<Self> {
        let factory = gst::DeviceProviderFactory::find("pipewiredeviceprovider")?;
        let factory = factory.load().ok()?;
        let provider = glib::Object::with_type(factory.device_provider_type());
        let provider = provider.downcast::<gst::DeviceProvider>().ok()?;
        // Pelo número dela, a captura usa esta mesma conexão.
        provider.set_property("fd", choice.remote.as_raw_fd());

        let ours = Arc::new(OnceLock::new());
        let (tell, news) = mpsc::channel();
        let watched = ours.clone();
        provider.bus().set_sync_handler(move |_, message| {
            match message.view() {
                gst::MessageView::DeviceAdded(_) => {
                    let _ = tell.send(());
                }
                gst::MessageView::DeviceRemoved(removed) => {
                    let serial = number::<u64>(&removed.device(), "serial");
                    if serial.is_some() && serial.as_ref() == watched.get() {
                        gone();
                    }
                }
                _ => {}
            }
            gst::BusSyncReply::Drop
        });
        provider.start().ok()?;
        let watch = Watch(provider);

        let find = || {
            let devices = watch.0.devices();
            let mut devices = devices.iter();
            devices
                .find(|device| number(device, "id") == Some(choice.node))
                .cloned()
        };
        let limit = Instant::now() + PATIENCE;
        let device = loop {
            if let Some(device) = find() {
                break device;
            }
            let patience = limit.saturating_duration_since(Instant::now());
            news.recv_timeout(patience).ok()?;
        };
        let serial = number::<u64>(&device, "serial")?;
        // Com outro número, o escolhido já saiu, e alguém ficou no lugar dele.
        if choice.serial.is_some_and(|chosen| chosen != serial) || is_hardware(&device) {
            return None;
        }
        ours.set(serial).ok()?;
        // Se ele saiu antes de `ours` valer, ninguém avisou.
        find().filter(|device| number(device, "serial") == Some(serial))?;
        Some(Self {
            serial,
            _watch: watch,
        })
    }
}

fn number<T: for<'a> glib::value::FromValue<'a> + 'static>(
    device: &gst::Device,
    name: &str,
) -> Option<T> {
    device.find_property(name)?;
    device.property_value(name).get().ok()
}

/// Se é uma câmera ou outro aparelho, e não uma imagem que um programa produz.
fn is_hardware(device: &gst::Device) -> bool {
    device.properties().is_some_and(|props| {
        props.has_field("device.api") || props.get::<&str>("media.role") == Ok("Camera")
    })
}
