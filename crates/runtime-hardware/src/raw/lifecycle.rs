use crate::HardwareBroker;
use anyhow::Result;
use firemage_wire::{HardwareAccess, HardwareGrants};
use std::collections::BTreeMap;

impl HardwareBroker<'_> {
    /// Retire removed leases before another backend may claim the same physical device.
    pub(crate) async fn retire_raw_usb(
        &self,
        vm: &firemage_orm::vms::Model,
        desired: &HardwareGrants,
    ) -> Result<()> {
        self.recover_raw_usb().await?;
        let _operations = self.hardware.raw.operations.lock().await;
        let grants: BTreeMap<_, _> = desired
            .grants
            .iter()
            .filter(|grant| grant.access == HardwareAccess::RawUsb)
            .map(|grant| (grant.id, grant))
            .collect();
        let host = if grants.is_empty() {
            None
        } else {
            Some(self.usb_host().await?)
        };
        let run = firemage_queries::active_run(self.host.db(), &vm.owner_id, &vm.id)
            .await?
            .map(|run| run.id);
        let mut removed = Vec::new();
        {
            let mut active = self.hardware.raw.active.lock().await;
            let ids: Vec<_> = active
                .keys()
                .filter(|(id, _)| id == &vm.id)
                .cloned()
                .collect();
            let mut samples = Vec::new();
            for id in ids {
                let std::collections::btree_map::Entry::Occupied(mut entry) =
                    active.entry(id.clone())
                else {
                    continue;
                };
                let item = entry.get_mut();
                let worker = item.worker.as_ref().filter(|worker| worker.is_running());
                let same = vm.state == "running"
                    && self.is_raw_usb_enabled()
                    && item.vm.owner_id == vm.owner_id
                    && item.vm.pid == vm.pid
                    && item.vm.process_start == vm.process_start
                    && item.row.run_id == run
                    && grants.get(&id.1).is_some_and(|grant| **grant == item.grant)
                    && item
                        .adapter
                        .as_ref()
                        .is_some_and(|adapter| adapter.is_running())
                    && host
                        .as_ref()
                        .is_some_and(|host| host.ensure_current(&item.key).is_ok());
                if same && let Some(worker) = worker {
                    item.recording = desired.recording;
                    let status = worker.status();
                    samples.push((id, status));
                } else {
                    removed.push(entry.remove());
                }
            }
            for item in &removed {
                tracing::info!(vm = %vm.id, grant = %item.grant.id, device = %item.grant.device, "raw USB device detached");
                item.revoke();
            }
            for (id, status) in samples {
                if let Some(active) = active.get_mut(&id) {
                    self.sample_raw_usb(active, &status).await;
                }
            }
        }
        let mut failure = None;
        for item in removed {
            if let Err(error) = self.cleanup_raw_usb(item).await {
                failure = Some(error);
            }
        }
        if vm.state != "running" || grants.is_empty() {
            self.clear_raw_failures(&vm.id);
        }
        self.hardware
            .raw
            .failures
            .lock()
            .map_err(|_| anyhow::anyhow!("raw USB failures unavailable"))?
            .retain(|(id, grant), _| id != &vm.id || grants.contains_key(grant));
        self.hardware
            .raw
            .seen
            .lock()
            .map_err(|_| anyhow::anyhow!("raw USB history unavailable"))?
            .retain(|(id, grant)| id != &vm.id || grants.contains_key(grant));
        failure.map_or(Ok(()), Err)
    }

    pub(crate) async fn reconcile_raw_usb(
        &self,
        vm: &firemage_orm::vms::Model,
        desired: &HardwareGrants,
    ) -> Result<()> {
        let _operations = self.hardware.raw.operations.lock().await;
        let grants: Vec<_> = desired
            .grants
            .iter()
            .filter(|grant| grant.access == HardwareAccess::RawUsb)
            .collect();
        if vm.state != "running" || grants.is_empty() {
            return Ok(());
        }
        let inventory = self.raw_inventory().await?;
        let mut failure = None;
        for grant in grants {
            let id = grant.id;
            if self
                .hardware
                .raw
                .active
                .lock()
                .await
                .contains_key(&(vm.id.clone(), id))
            {
                continue;
            }
            if let Some(reason) = self.raw_retry_wait(&vm.id, id) {
                failure = Some(anyhow::anyhow!(reason));
                continue;
            }
            let result = async {
                let device = self
                    .resolve_raw_device(&vm.owner_id, grant.device, &inventory)
                    .await?;
                self.attach_raw_usb(vm, grant.clone(), device, desired.recording)
                    .await
            }
            .await;
            match result {
                Ok(active) => {
                    tracing::info!(vm = %vm.id, grant = %id, device = %grant.device, generation = active.generation, "raw USB device attached");
                    self.hardware
                        .raw
                        .active
                        .lock()
                        .await
                        .insert((vm.id.clone(), id), active);
                }
                Err(error) => {
                    tracing::warn!(vm = %vm.id, grant = %id, device = %grant.device, error = %format_args!("{error:#}"), "raw USB attach failed");
                    self.raw_failed(vm, grant, &error, desired.recording).await;
                    failure = Some(error);
                }
            }
        }
        failure.map_or(Ok(()), Err)
    }

    pub(crate) async fn stop_raw_usb_vm(&self, id: &str) -> Result<()> {
        let _operations = self.hardware.raw.operations.lock().await;
        let removed = {
            let mut active = self.hardware.raw.active.lock().await;
            let ids: Vec<_> = active.keys().filter(|(vm, _)| vm == id).cloned().collect();
            ids.into_iter()
                .filter_map(|id| active.remove(&id))
                .collect::<Vec<_>>()
        };
        for active in &removed {
            tracing::info!(vm = id, grant = %active.grant.id, device = %active.grant.device, "raw USB device detached");
            active.revoke();
        }
        let mut result = Ok(());
        for active in removed {
            result = self.cleanup_raw_usb(active).await.and(result);
        }
        result
    }
}
