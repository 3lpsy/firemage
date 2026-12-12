use super::{
    BluetoothTarget, HostBluetoothBackend,
    activation::Activation,
    leases::{Control, Notification},
};
use crate::HardwareFence;
use anyhow::{Result, ensure};
use firemage_hardware_bluetooth::{BluetoothFailure, BluetoothReply, BluetoothRequest, WriteKind};
use std::collections::{BTreeSet, HashMap};
use uuid::Uuid;
use zbus::zvariant::Value;
impl HostBluetoothBackend {
    pub(super) async fn request(
        &self,
        authority: Uuid,
        target: &BluetoothTarget,
        request: BluetoothRequest,
        fence: &HardwareFence,
    ) -> Result<BluetoothReply> {
        let _operation = self.operations.lock().await;
        fence.ensure_open()?;
        self.ensure_epoch().await?;
        self.ensure_current(target)?;
        self.retire();
        match &request {
            BluetoothRequest::Read { .. }
            | BluetoothRequest::Write { .. }
            | BluetoothRequest::Notify { .. }
            | BluetoothRequest::Disconnect { .. } => self.ensure_control(authority, target).await?,
            _ => {}
        }
        let mut result = BluetoothReply::Empty;
        match request {
            BluetoothRequest::Discover { enabled, .. } => {
                self.scan(authority, target, enabled, Some(fence)).await?
            }
            BluetoothRequest::SetDiscoveryFilter { filter, .. } => filter.ensure_valid()?,
            BluetoothRequest::Connect { .. } => {
                let device = target.device.as_ref().ok_or(BluetoothFailure::Denied)?;
                let owner = self
                    .leases()?
                    .controls
                    .get(&device.id)
                    .map(|lease| lease.authority);
                if owner.is_some_and(|owner| owner != authority) {
                    return Err(BluetoothFailure::Busy.into());
                }
                if owner == Some(authority) {
                    if self.connected(target).await? {
                        return Ok(BluetoothReply::Empty);
                    }
                    self.inventory
                        .write()
                        .map_err(|_| anyhow::anyhow!("Bluetooth inventory unavailable"))?
                        .disconnect(&device.path);
                    self.retire();
                    return Err(BluetoothFailure::Unavailable.into());
                }
                if self.connected(target).await? {
                    return Err(BluetoothFailure::Busy.into());
                }
                let mut activation = Activation::new(self);
                if let Err(error) = self.call(target, "Connect", &(), Some(fence)).await {
                    activation.rejected(&error);
                    return Err(error);
                }
                self.leases()?.controls.insert(
                    device.id,
                    Control {
                        device: device.clone(),
                        authority,
                    },
                );
                activation.commit();
            }
            BluetoothRequest::Disconnect { .. } => {
                let mut activation = Activation::new(self);
                if let Err(error) = self.call(target, "Disconnect", &(), Some(fence)).await {
                    activation.rejected(&error);
                    return Err(error);
                }
                if let Some(device) = &target.device {
                    self.inventory
                        .write()
                        .map_err(|_| anyhow::anyhow!("Bluetooth inventory unavailable"))?
                        .disconnect(&device.path);
                }
                self.retire();
                activation.commit();
            }
            BluetoothRequest::Read { offset, .. } => {
                let options = HashMap::from([("offset", Value::from(offset))]);
                let reply = self
                    .call(target, "ReadValue", &(options,), Some(fence))
                    .await?;
                self.ensure_control(authority, target).await?;
                let value: Vec<u8> = reply.body().deserialize()?;
                ensure!(value.len() <= 65536, "GATT reply exceeds limit");
                result = BluetoothReply::Bytes(value);
            }
            BluetoothRequest::Write {
                offset,
                kind,
                value,
                ..
            } => {
                ensure!(value.len() <= 65536, "GATT value exceeds limit");
                let kind = match kind {
                    WriteKind::Request => "request",
                    WriteKind::Command => "command",
                    WriteKind::Reliable => "reliable",
                };
                let options =
                    HashMap::from([("offset", Value::from(offset)), ("type", Value::from(kind))]);
                self.call(target, "WriteValue", &(value, options), Some(fence))
                    .await?;
            }
            BluetoothRequest::Notify { enabled, .. } => {
                self.notify(authority, target, enabled, fence).await?
            }
            BluetoothRequest::Objects => anyhow::bail!("Bluetooth object resolution is host-only"),
        }
        fence.ensure_open()?;
        Ok(result)
    }
    async fn ensure_control(&self, authority: Uuid, target: &BluetoothTarget) -> Result<()> {
        self.ensure_current(target)?;
        let device = target.device.as_ref().ok_or(BluetoothFailure::Denied)?;
        let owner = self
            .leases()?
            .controls
            .get(&device.id)
            .filter(|lease| lease.device == *device)
            .map(|lease| lease.authority);
        let connected = self.connected(target).await?;
        if !connected {
            self.inventory
                .write()
                .map_err(|_| anyhow::anyhow!("Bluetooth inventory unavailable"))?
                .disconnect(&device.path);
            self.retire();
            return Err(BluetoothFailure::Unavailable.into());
        }
        if owner != Some(authority) {
            return Err(BluetoothFailure::Busy.into());
        }
        self.ensure_current(target)?;
        Ok(())
    }
    async fn notify(
        &self,
        authority: Uuid,
        target: &BluetoothTarget,
        enabled: bool,
        fence: &HardwareFence,
    ) -> Result<()> {
        if enabled {
            let first = !self.leases()?.notifications.contains_key(&target.id);
            if first {
                let mut activation = Activation::new(self);
                let reply = match self.call(target, "StartNotify", &(), Some(fence)).await {
                    Ok(reply) => reply,
                    Err(error) => {
                        activation.rejected(&error);
                        return Err(error);
                    }
                };
                self.ensure_control(authority, target).await?;
                self.leases()?.notifications.insert(
                    target.id,
                    Notification {
                        target: target.clone(),
                        since: reply.recv_position(),
                        owners: BTreeSet::from([authority]),
                        value: None,
                    },
                );
                activation.commit();
            }
            self.leases()?
                .notifications
                .get_mut(&target.id)
                .ok_or(BluetoothFailure::Unavailable)?
                .owners
                .insert(authority);
        } else {
            let last = {
                let mut leases = self.leases()?;
                leases
                    .notifications
                    .get_mut(&target.id)
                    .is_some_and(|lease| lease.owners.remove(&authority) && lease.owners.is_empty())
            };
            if last {
                self.leases()?.notifications.remove(&target.id);
                let mut activation = Activation::new(self);
                self.call(target, "StopNotify", &(), Some(fence)).await?;
                activation.commit();
            }
        }
        Ok(())
    }
}
