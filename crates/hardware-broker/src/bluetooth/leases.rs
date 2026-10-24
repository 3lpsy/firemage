use super::{BluetoothDeviceTarget, BluetoothInventory, BluetoothTarget, HostBluetoothBackend};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub(super) struct Control {
    pub device: BluetoothDeviceTarget,
    pub authority: Uuid,
}
pub(super) struct Notification {
    pub target: BluetoothTarget,
    pub since: zbus::message::Sequence,
    pub owners: BTreeSet<Uuid>,
    pub value: Option<Vec<u8>>,
}
pub(super) struct Scan {
    pub target: BluetoothTarget,
    pub owners: BTreeMap<Uuid, tokio::time::Instant>,
}
#[derive(Default)]
pub(super) struct Leases {
    pub controls: BTreeMap<Uuid, Control>,
    pub notifications: BTreeMap<Uuid, Notification>,
    pub scans: BTreeMap<Uuid, Scan>,
}
impl Leases {
    pub fn retire(&mut self, inventory: &BluetoothInventory) {
        self.controls.retain(|_, lease| {
            inventory
                .objects
                .get(&lease.device.path)
                .is_some_and(|object| {
                    object.id == lease.device.id && object.connection == lease.device.connection
                })
        });
        self.notifications
            .retain(|_, lease| lease.target.is_current(inventory));
        self.scans
            .retain(|_, lease| lease.target.is_current(inventory));
    }
}
impl HostBluetoothBackend {
    pub(super) async fn release_leases(&self, authority: Uuid) -> anyhow::Result<()> {
        let _operation = self.operations.lock().await;
        self.retire();
        let (scans, notifications) = {
            let mut leases = self.leases.lock().unwrap();
            let mut scans = Vec::new();
            leases.scans.retain(|_, lease| {
                lease.owners.remove(&authority);
                if lease.owners.is_empty() {
                    scans.push(lease.target.clone());
                    false
                } else {
                    true
                }
            });
            let mut notifications = Vec::new();
            leases.notifications.retain(|_, lease| {
                lease.owners.remove(&authority);
                if lease.owners.is_empty() {
                    notifications.push(lease.target.clone());
                    false
                } else {
                    true
                }
            });
            leases
                .controls
                .retain(|_, lease| lease.authority != authority);
            (scans, notifications)
        };
        for (target, method) in scans
            .into_iter()
            .map(|target| (target, "StopDiscovery"))
            .chain(
                notifications
                    .into_iter()
                    .map(|target| (target, "StopNotify")),
            )
        {
            if self.ensure_current(&target).is_err() {
                continue;
            }
            let mut activation = super::activation::Activation::new(self);
            let result = self.call(&target, method, &(), None).await;
            if result.is_ok() {
                activation.commit();
            }
            if result.is_err() {
                self.revoke();
                break;
            }
        }
        Ok(())
    }
}
