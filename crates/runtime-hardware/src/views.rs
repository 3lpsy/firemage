use super::HardwareActor;
use crate::HardwareBroker;
use firemage_wire::{
    HardwareAccess, HardwareDevice, HardwareGrants, HardwareIdentity, HardwareLifetime,
    HardwareObservation, HardwareState, HardwareVmReference, VmHardware,
};
use std::{collections::BTreeMap, sync::atomic::Ordering};

impl HardwareBroker<'_> {
    pub(super) async fn hardware_references(
        &self,
        scope: Option<&str>,
    ) -> anyhow::Result<BTreeMap<String, Vec<HardwareVmReference>>> {
        let mut references = BTreeMap::<String, Vec<HardwareVmReference>>::new();
        for vm in firemage_queries::vms(self.host.db(), scope).await? {
            if let Some(row) =
                firemage_queries::vm_hardware(self.host.db(), &vm.owner_id, &vm.id).await?
            {
                let desired: HardwareGrants = serde_json::from_str(&row.desired)?;
                for grant in desired.grants {
                    references
                        .entry(grant.device.to_string())
                        .or_default()
                        .push(HardwareVmReference {
                            vm_id: vm.id.parse()?,
                            vm_name: vm.name.clone(),
                            access: grant.access,
                        });
                }
            }
        }
        Ok(references)
    }

    pub(super) async fn hardware_device_view(
        &self,
        row: firemage_orm::hardware_devices::Model,
        observations: &[HardwareObservation],
        references: &BTreeMap<String, Vec<HardwareVmReference>>,
    ) -> anyhow::Result<HardwareDevice> {
        let identity: HardwareIdentity = serde_json::from_str(&row.identity)?;
        let lifetime: HardwareLifetime = serde_json::from_str(&row.lifetime)?;
        let present = observations.iter().any(|item| {
            super::raw::is_observation_match(&identity, item)
                && (item.lifetime == lifetime
                    || matches!(
                        identity,
                        HardwareIdentity::RawUsb {
                            observation: Some(_),
                            ..
                        }
                    ))
                && (lifetime == HardwareLifetime::Durable || item.id.to_string() == row.observation)
        });
        let busy = present
            && self
                .hardware
                .backends
                .get()
                .and_then(|backends| backends.bluetooth.as_ref())
                .is_some_and(|watcher| watcher.is_busy(&identity));
        let mut state = if busy {
            HardwareState::Busy
        } else if present {
            HardwareState::Present
        } else if lifetime == HardwareLifetime::Temporary {
            HardwareState::Expired
        } else {
            HardwareState::Unavailable
        };
        let attachments = references.get(&row.id).cloned().unwrap_or_default();
        let id = row.id.parse()?;
        let raw_status = if identity.method() == firemage_wire::HardwareMethod::RawUsb {
            self.raw_device_status(None, id).await
        } else {
            None
        };
        if let Some((current, _)) = &raw_status
            && state != HardwareState::Expired
        {
            state = *current;
        }
        let (mut active, mut up, mut down) = (0u32, 0u64, 0u64);
        let counters = self
            .hardware
            .device_counts
            .lock()
            .map_err(|_| anyhow::anyhow!("hardware device counters unavailable"))?;
        for attachment in &attachments {
            if let Some(counts) = counters.get(&(attachment.vm_id.to_string(), id)) {
                active = active.saturating_add(counts.active.load(Ordering::Relaxed));
                up = up.saturating_add(counts.up.load(Ordering::Relaxed));
                down = down.saturating_add(counts.down.load(Ordering::Relaxed));
            }
        }
        Ok(HardwareDevice {
            id,
            revision: row.revision.try_into()?,
            alias: row.alias,
            identity,
            lifetime,
            state,
            attachments,
            active_connections: active,
            bytes_up: up,
            bytes_down: down,
            error: if let Some((_, reason)) = raw_status {
                Some(reason)
            } else if busy {
                Some("Device control is held by another client. Release that connection before connecting.".into())
            } else {
                (!present).then(|| {
                    if lifetime == HardwareLifetime::Temporary {
                        "Temporary device observation expired.".into()
                    } else {
                        "Device is disconnected or unavailable.".into()
                    }
                })
            },
        })
    }

    pub async fn vm_hardware(&self, actor: &HardwareActor, id: &str) -> anyhow::Result<VmHardware> {
        let vm = self.hardware_vm_row(actor, id).await?;
        let _catalog = self.host.lock("hardware-catalog").await;
        self.hardware_vm_view(&vm).await
    }

    pub(super) async fn hardware_vm_view(
        &self,
        vm: &firemage_orm::vms::Model,
    ) -> anyhow::Result<VmHardware> {
        let row = firemage_queries::vm_hardware(self.host.db(), &vm.owner_id, &vm.id).await?;
        let (revision, desired, endpoints, pending, error) = if let Some(row) = row {
            (
                row.revision.try_into()?,
                serde_json::from_str::<HardwareGrants>(&row.desired)?,
                serde_json::from_str(&row.endpoints)?,
                row.pending,
                row.error,
            )
        } else {
            (
                0,
                HardwareGrants::default(),
                Default::default(),
                false,
                None,
            )
        };
        let observations = if desired.grants.is_empty() {
            Vec::new()
        } else {
            self.hardware_observations().await?
        };
        let mut references = self.hardware_references(Some(&vm.owner_id)).await?;
        for attachments in references.values_mut() {
            attachments.retain(|attachment| attachment.vm_id.to_string() == vm.id);
        }
        let authority = self
            .hardware
            .sessions
            .lock()
            .await
            .get(&vm.id)
            .and_then(|active| active.bluetooth.clone());
        let mut devices = Vec::new();
        for grant in &desired.grants {
            let row = firemage_queries::hardware_device(
                self.host.db(),
                Some(&vm.owner_id),
                &grant.device.to_string(),
            )
            .await?;
            let mut device = self
                .hardware_device_view(row, &observations, &references)
                .await?;
            if device.identity.method() == firemage_wire::HardwareMethod::RawUsb {
                if let Some((state, reason)) = self.raw_device_status(Some(&vm.id), device.id).await
                {
                    if device.state != HardwareState::Expired {
                        device.state = state;
                    }
                    device.error = Some(reason);
                } else if device.state == HardwareState::Busy {
                    device.state = HardwareState::Present;
                    device.error = None;
                }
            }
            if matches!(device.state, HardwareState::Present | HardwareState::Busy)
                && device.identity.method() == firemage_wire::HardwareMethod::Bluetooth
            {
                let busy = grant.access == HardwareAccess::Device
                    && authority
                        .as_ref()
                        .map_or(device.state == HardwareState::Busy, |authority| {
                            authority.is_busy(grant.device)
                        });
                device.state = if busy {
                    HardwareState::Busy
                } else {
                    HardwareState::Present
                };
                device.error = busy.then(|| "Device control is held by another client. Release that connection before connecting.".into());
            }
            devices.push(device);
        }
        let mut raw_usb = self.raw_host_capability().await;
        if raw_usb.state == HardwareState::Present {
            let spec = serde_json::from_str(&vm.spec)?;
            raw_usb = self.raw_guest_capability(vm, &spec).await;
        }
        let counters = self.hardware.counts.lock().await;
        let counts = counters.get(&vm.id);
        Ok(VmHardware {
            vm_id: vm.id.parse()?,
            revision,
            desired,
            endpoints,
            devices,
            active_connections: counts.map_or(0, |item| item.active.load(Ordering::Relaxed)),
            bytes_up: counts.map_or(0, |item| item.up.load(Ordering::Relaxed)),
            bytes_down: counts.map_or(0, |item| item.down.load(Ordering::Relaxed)),
            pending,
            error,
            raw_usb: Some(raw_usb),
        })
    }
}
