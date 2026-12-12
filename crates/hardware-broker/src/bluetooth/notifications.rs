use super::{BluetoothAuthority, BluetoothTarget, HostBluetoothBackend, leases::Leases};
use anyhow::{Result, ensure};
use firemage_hardware_bluetooth::{BluetoothEvent, BluetoothObjectKind as Kind, BluetoothValue};
use std::collections::BTreeMap;
use uuid::Uuid;
use zbus::message::Sequence;

impl HostBluetoothBackend {
    /// A queued signal from an earlier subscription cannot reach a replacement owner.
    pub(super) fn notification_owners(
        &self,
        target: &BluetoothTarget,
        position: Sequence,
    ) -> Vec<Uuid> {
        let Ok(leases) = self.leases.lock() else {
            return Vec::new();
        };
        let Ok(inventory) = self.inventory.read() else {
            return Vec::new();
        };
        if self.cancel.is_cancelled() || !target.is_current(&inventory) {
            return Vec::new();
        }
        notification_owner(&leases, target, position)
            .into_iter()
            .collect()
    }

    /// Cache only a sample accepted by the current subscription and its exclusive device owner.
    pub(super) fn cache_notification(
        &self,
        target: &BluetoothTarget,
        position: Sequence,
        value: &[u8],
    ) -> Vec<Uuid> {
        let Ok(mut leases) = self.leases.lock() else {
            return Vec::new();
        };
        let Ok(inventory) = self.inventory.read() else {
            return Vec::new();
        };
        if self.cancel.is_cancelled() || !target.is_current(&inventory) {
            return Vec::new();
        }
        let Some(owner) = notification_owner(&leases, target, position) else {
            return Vec::new();
        };
        let Some(lease) = leases.notifications.get_mut(&target.id) else {
            return Vec::new();
        };
        lease.value = Some(value.to_vec());
        vec![owner]
    }
}

fn notification_owner(
    leases: &Leases,
    target: &BluetoothTarget,
    position: Sequence,
) -> Option<Uuid> {
    let device = target.device.as_ref()?;
    let control = leases
        .controls
        .get(&device.id)
        .filter(|control| control.device == *device)?;
    leases
        .notifications
        .get(&target.id)
        .filter(|lease| {
            lease.target == *target
                && position > lease.since
                && lease.owners.contains(&control.authority)
        })
        .map(|_| control.authority)
}

impl BluetoothAuthority {
    pub(super) fn notification(&self, target: &BluetoothTarget, value: &[u8]) -> Result<()> {
        self.ensure_current()?;
        ensure!(value.len() <= 65536, "GATT value exceeds limit");
        if target.kind != Kind::Characteristic
            || !self.backend.visibility(self.id, target).notifying
        {
            return Ok(());
        }
        // Establish the guest object first; ordinary changes omit characteristic Value.
        self.changed()?;
        let Some(object) = self
            .visible()?
            .into_iter()
            .find(|object| object.id == target.id.simple().to_string())
        else {
            return Ok(());
        };
        let events = self
            .events
            .lock()
            .map_err(|_| anyhow::anyhow!("Bluetooth event stream unavailable"))?;
        self.fence.ensure_open()?;
        if !self.backend.visibility(self.id, target).notifying {
            return Ok(());
        }
        if let Some(events) = events.as_ref() {
            events
                .try_send(BluetoothEvent::Properties {
                    path: object.path,
                    kind: Kind::Characteristic,
                    values: BTreeMap::from([(
                        "Value".into(),
                        BluetoothValue::Bytes(value.to_vec()),
                    )]),
                    invalidated: Vec::new(),
                })
                .map_err(|_| anyhow::anyhow!("Bluetooth event queue exceeded"))?;
        }
        Ok(())
    }
}
