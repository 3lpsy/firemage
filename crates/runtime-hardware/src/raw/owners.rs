use super::{journal::Journal, state::PhysicalOwner};
use crate::HardwareBroker;
use anyhow::{Context, Result};
use firemage_hardware_usbip::{UsbHost, UsbWorkerGroup};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use uuid::Uuid;

impl HardwareBroker<'_> {
    pub(super) fn raw_worker_parent(&self) -> String {
        format!(
            "{}-usb",
            self.host
                .config()
                .jailer_cgroup_parent
                .as_deref()
                .unwrap_or("firemage")
        )
    }

    pub(super) async fn raw_recovery_owner(
        &self,
        host: Arc<UsbHost>,
        journal: &Journal,
    ) -> Result<Arc<PhysicalOwner>> {
        let id = journal.workers.lease;
        if let Some(owner) = self
            .hardware
            .raw
            .owners
            .lock()
            .map_err(|_| anyhow::anyhow!("USB recovery owners unavailable"))?
            .get(&id)
            .cloned()
        {
            return Ok(owner);
        }
        let permit = self
            .hardware
            .raw
            .permits
            .clone()
            .try_acquire_many_owned(2)
            .context("raw USB recovery worker capacity exhausted")?;
        let parent = self.raw_worker_parent();
        let workers = journal.workers.clone();
        let saved = journal.device.clone();
        let owner = firemage_runtime_host::spawn_blocking_operation(move || {
            let group = UsbWorkerGroup::recover(workers, &parent, host.boot_id())?.map(Arc::new);
            let prepared = Arc::new(Mutex::new(host.recover_usbfs(saved)?));
            anyhow::Ok(Arc::new(PhysicalOwner {
                prepared,
                group,
                _permit: Some(permit),
                restored: std::sync::atomic::AtomicBool::new(false),
            }))
        })
        .await??;
        self.hardware
            .raw
            .owners
            .lock()
            .map_err(|_| anyhow::anyhow!("USB recovery owners unavailable"))?
            .insert(id, owner.clone());
        Ok(owner)
    }

    pub(super) fn forget_restored_owners(
        &self,
        journals: &[firemage_orm::hardware_usb_leases::Model],
        active: &[String],
    ) -> Result<()> {
        let retired: Vec<_> = self
            .hardware
            .raw
            .owners
            .lock()
            .map_err(|_| anyhow::anyhow!("USB recovery owners unavailable"))?
            .iter()
            .filter(|(id, owner)| {
                owner.restored.load(std::sync::atomic::Ordering::Acquire)
                    && !journals.iter().any(|row| row.id == id.to_string())
                    && !active.contains(&id.to_string())
            })
            .map(|(id, owner)| {
                anyhow::Ok((
                    *id,
                    owner
                        .prepared
                        .lock()
                        .map_err(|_| anyhow::anyhow!("USB host device unavailable"))?
                        .saved()
                        .key
                        .clone(),
                ))
            })
            .collect::<Result<_>>()?;
        for (id, key) in retired {
            self.hardware.claims.release_raw(&key, id);
            self.forget_raw_owner(id)?;
        }
        Ok(())
    }

    pub(super) fn forget_raw_owner(&self, id: Uuid) -> Result<()> {
        self.hardware
            .raw
            .owners
            .lock()
            .map_err(|_| anyhow::anyhow!("USB recovery owners unavailable"))?
            .remove(&id);
        Ok(())
    }
}

impl PhysicalOwner {
    pub async fn ensure_stopped(&self) -> Result<()> {
        if let Some(group) = self.group.clone() {
            firemage_runtime_host::spawn_blocking_operation(move || {
                group.ensure_stopped(Duration::from_secs(3))
            })
            .await??;
        }
        Ok(())
    }

    pub async fn prepare_restore(&self) -> Result<firemage_hardware_usbip::SavedUsbfsDevice> {
        if self.restored.load(std::sync::atomic::Ordering::Acquire) {
            return Ok(self
                .prepared
                .lock()
                .map_err(|_| anyhow::anyhow!("USB host device unavailable"))?
                .saved()
                .clone());
        }
        let prepared = self.prepared.clone();
        firemage_runtime_host::spawn_blocking_operation(move || {
            Ok(prepared
                .lock()
                .map_err(|_| anyhow::anyhow!("USB host device unavailable"))?
                .prepare_restore()?
                .clone())
        })
        .await?
    }

    pub async fn restore(&self) -> Result<()> {
        if self.restored.load(std::sync::atomic::Ordering::Acquire) {
            return Ok(());
        }
        let prepared = self.prepared.clone();
        firemage_runtime_host::spawn_blocking_operation(move || {
            prepared
                .lock()
                .map_err(|_| anyhow::anyhow!("USB host device unavailable"))?
                .restore()
        })
        .await??;
        if let Some(group) = self.group.clone() {
            firemage_runtime_host::spawn_blocking_operation(move || group.remove()).await??;
        }
        self.restored
            .store(true, std::sync::atomic::Ordering::Release);
        Ok(())
    }
}
