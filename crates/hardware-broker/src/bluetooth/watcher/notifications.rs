use super::super::{BluetoothTarget, HostBluetoothBackend};
use super::BluetoothWatcher;
use anyhow::{Result, ensure};
use firemage_hardware_bluetooth::BluetoothObjectKind as Kind;
use std::collections::HashMap;
use zbus::zvariant::OwnedValue;

impl BluetoothWatcher {
    /// Deliver each sample from its signal, without a later inventory read replacing its bytes.
    pub(in crate::bluetooth) async fn notification(
        &self,
        backend: &HostBluetoothBackend,
        message: &zbus::Message,
    ) -> Result<bool> {
        let header = message.header();
        if message.message_type() != zbus::message::Type::Signal
            || header.sender().map(|value| value.as_str()) != Some(backend.owner.as_str())
            || header.interface().map(|value| value.as_str())
                != Some("org.freedesktop.DBus.Properties")
            || header.member().map(|value| value.as_str()) != Some("PropertiesChanged")
        {
            return Ok(false);
        }
        ensure!(
            message.data().len() <= 1024 * 1024 && header.unix_fds().unwrap_or(0) == 0,
            "Bluetooth signal exceeds limits"
        );
        let (interface, mut values, invalidated): (
            String,
            HashMap<String, OwnedValue>,
            Vec<String>,
        ) = message.body().deserialize()?;
        if interface != "org.bluez.GattCharacteristic1" {
            return Ok(false);
        }
        let Some(value) = values.remove("Value") else {
            return Ok(false);
        };
        let value = Vec::<u8>::try_from(value)?;
        ensure!(value.len() <= 65536, "GATT value exceeds limit");
        let only_value = values.is_empty() && invalidated.is_empty();
        let Some(path) = header.path() else {
            return Ok(only_value);
        };
        // Start/StopNotify publish their lease under this lock; queued samples use that same boundary.
        let _operation = backend.operations.lock().await;
        let Ok(target) = BluetoothTarget::resolve(
            &*self
                .inventory
                .read()
                .map_err(|_| anyhow::anyhow!("Bluetooth inventory unavailable"))?,
            path.as_str(),
        ) else {
            return Ok(only_value);
        };
        if target.kind != Kind::Characteristic {
            return Ok(only_value);
        }
        let position = message.recv_position();
        let owners = backend.notification_owners(&target, position);
        if owners.is_empty() {
            return Ok(only_value);
        }
        backend.ensure_epoch().await?;
        if backend.ensure_current(&target).is_err() {
            return Ok(only_value);
        }
        let current = backend.cache_notification(&target, position, &value);
        self.deliver_notification(&target, &value, |id| {
            owners.contains(&id) && current.contains(&id)
        });
        Ok(only_value)
    }
}
