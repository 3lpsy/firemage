#![allow(unsafe_code)]
use super::{BluetoothInventory, BluetoothTarget, leases::Leases};
use crate::HardwareFence;
use anyhow::{Result, ensure};
use firemage_hardware_bluetooth::{BluetoothReply, BluetoothRequest};
use std::{
    sync::{Arc, Mutex, RwLock},
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zbus::{Connection, zvariant::OwnedValue};

pub type BackendFuture<'a, T> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<T>> + Send + 'a>>;
#[derive(Clone, Default)]
pub struct BluetoothVisibility {
    pub controlled: bool,
    pub notifying: bool,
    pub busy: bool,
    pub value: Option<Vec<u8>>,
}
pub trait BluetoothBackend: Send + Sync {
    fn execute<'a>(
        &'a self,
        authority: Uuid,
        target: &'a BluetoothTarget,
        request: BluetoothRequest,
        fence: &'a HardwareFence,
    ) -> BackendFuture<'a, BluetoothReply>;
    fn release(&self, authority: Uuid) -> BackendFuture<'_, ()>;
    fn renew(&self, authority: Uuid) -> BackendFuture<'_, ()>;
    fn visibility(&self, _authority: Uuid, _target: &BluetoothTarget) -> BluetoothVisibility {
        BluetoothVisibility::default()
    }
}
pub struct HostBluetoothBackend {
    pub(crate) connection: Connection,
    pub(crate) owner: String,
    pub(crate) cancel: CancellationToken,
    shutdown: super::transport::Transport,
    pub(super) inventory: Arc<RwLock<BluetoothInventory>>,
    pub(super) leases: Mutex<Leases>,
    pub(super) operations: tokio::sync::Mutex<()>,
}
impl HostBluetoothBackend {
    pub(crate) fn new(
        connection: Connection,
        owner: String,
        cancel: CancellationToken,
        shutdown: std::os::fd::OwnedFd,
        inventory: Arc<RwLock<BluetoothInventory>>,
    ) -> Self {
        Self {
            connection,
            owner,
            cancel,
            shutdown: super::transport::Transport(shutdown),
            inventory,
            leases: Mutex::default(),
            operations: tokio::sync::Mutex::new(()),
        }
    }
    pub(crate) fn revoke(&self) {
        use std::os::fd::AsRawFd;
        self.cancel.cancel();
        unsafe {
            libc::shutdown(self.shutdown.0.as_raw_fd(), libc::SHUT_RDWR);
        }
        if let Ok(mut leases) = self.leases.lock() {
            *leases = Leases::default();
        }
    }
    pub(super) fn leases(&self) -> Result<std::sync::MutexGuard<'_, Leases>> {
        self.leases.lock().map_err(|error| {
            drop(error);
            self.revoke();
            anyhow::anyhow!("Bluetooth leases unavailable")
        })
    }
    pub async fn ensure_epoch(&self) -> Result<()> {
        ensure!(!self.cancel.is_cancelled(), "Bluetooth backend unavailable");
        let message = self
            .connection
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "GetNameOwner",
                &("org.bluez",),
            )
            .await?;
        let owner: String = message.body().deserialize()?;
        if owner != self.owner || self.cancel.is_cancelled() {
            self.revoke();
            anyhow::bail!("Bluetooth daemon changed");
        }
        Ok(())
    }
    pub(super) fn ensure_current(&self, target: &BluetoothTarget) -> Result<()> {
        ensure!(
            !self.cancel.is_cancelled()
                && target.is_current(
                    &*self
                        .inventory
                        .read()
                        .map_err(|_| anyhow::anyhow!("Bluetooth inventory unavailable"))?
                ),
            "Bluetooth object expired"
        );
        Ok(())
    }
    pub(super) async fn call<B: serde::ser::Serialize + zbus::zvariant::DynamicType>(
        &self,
        target: &BluetoothTarget,
        method: &str,
        body: &B,
        fence: Option<&HardwareFence>,
    ) -> Result<zbus::Message> {
        self.ensure_epoch().await?;
        self.ensure_current(target)?;
        if let Some(fence) = fence {
            fence.ensure_open()?;
        }
        let reply = self
            .connection
            .call_method(
                Some(self.owner.as_str()),
                target.path.as_str(),
                Some(target.kind.interface()),
                method,
                body,
            )
            .await?;
        ensure!(
            reply.header().unix_fds().unwrap_or(0) == 0 && reply.data().len() <= 1024 * 1024,
            "Bluetooth reply exceeds limits"
        );
        self.ensure_epoch().await?;
        if method != "Disconnect" {
            self.ensure_current(target)?;
        }
        if let Some(fence) = fence {
            fence.ensure_open()?;
        }
        Ok(reply)
    }
    pub(super) async fn connected(&self, target: &BluetoothTarget) -> Result<bool> {
        self.ensure_current(target)?;
        let device = target
            .device
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Bluetooth device required"))?;
        let reply = self
            .connection
            .call_method(
                Some(self.owner.as_str()),
                device.path.as_str(),
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.bluez.Device1", "Connected"),
            )
            .await?;
        self.ensure_current(target)?;
        Ok(bool::try_from(reply.body().deserialize::<OwnedValue>()?)?)
    }
    pub(crate) fn retire(&self) {
        let retired = {
            match (self.leases.lock(), self.inventory.read()) {
                (Ok(mut leases), Ok(inventory)) => {
                    leases.retire(&inventory);
                    true
                }
                _ => false,
            }
        };
        if !retired {
            self.revoke();
        }
    }
}
impl BluetoothBackend for HostBluetoothBackend {
    fn execute<'a>(
        &'a self,
        authority: Uuid,
        target: &'a BluetoothTarget,
        request: BluetoothRequest,
        fence: &'a HardwareFence,
    ) -> BackendFuture<'a, BluetoothReply> {
        Box::pin(self.request(authority, target, request, fence))
    }
    fn release(&self, authority: Uuid) -> BackendFuture<'_, ()> {
        Box::pin(self.release_leases(authority))
    }
    fn renew(&self, authority: Uuid) -> BackendFuture<'_, ()> {
        Box::pin(async move {
            let _operation = self.operations.lock().await;
            self.retire();
            for lease in self.leases()?.scans.values_mut() {
                if let Some(deadline) = lease.owners.get_mut(&authority) {
                    *deadline = tokio::time::Instant::now() + Duration::from_secs(30);
                }
            }
            Ok(())
        })
    }
    fn visibility(&self, authority: Uuid, target: &BluetoothTarget) -> BluetoothVisibility {
        let (Ok(leases), Ok(inventory)) = (self.leases.lock(), self.inventory.read()) else {
            return BluetoothVisibility {
                busy: true,
                ..Default::default()
            };
        };
        if self.cancel.is_cancelled() || !target.is_current(&inventory) {
            return BluetoothVisibility::default();
        }
        let Some(device) = &target.device else {
            return BluetoothVisibility::default();
        };
        let owner = leases
            .controls
            .get(&device.id)
            .filter(|lease| lease.device == *device)
            .map(|lease| lease.authority);
        let connected = inventory
            .objects
            .get(&device.path)
            .is_some_and(|object| object.boolean("Connected"));
        let notification = leases.notifications.get(&target.id).filter(|lease| {
            owner == Some(authority) && lease.target == *target && lease.owners.contains(&authority)
        });
        BluetoothVisibility {
            controlled: owner == Some(authority),
            notifying: notification.is_some(),
            busy: owner.is_some_and(|owner| owner != authority) || (owner.is_none() && connected),
            value: notification.and_then(|lease| lease.value.clone()),
        }
    }
}
