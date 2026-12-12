use super::{
    journal::Journal,
    state::{Active, PhysicalOwner},
};
use crate::{HardwareBroker, RawGuestAttachment, claims::physical_key};
use anyhow::{Context, Result, ensure};
use firemage_hardware_usbip::{ObservedDevice, UsbWorkerGroup};
use firemage_wire::{HardwareGrant, VmSpec};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use uuid::Uuid;

impl HardwareBroker<'_> {
    pub(super) async fn attach_raw_usb(
        &self,
        vm: &firemage_orm::vms::Model,
        grant: HardwareGrant,
        device: ObservedDevice,
        recording: bool,
    ) -> Result<Active> {
        // A grant this VM held before is a reconnect, as the hardware events name it.
        let is_seen = self
            .hardware
            .raw
            .seen
            .lock()
            .is_ok_and(|seen| seen.contains(&(vm.id.clone(), grant.id)));
        let operation = if is_seen {
            firemage_trace_context::Operation::HardwareReconnect
        } else {
            firemage_trace_context::Operation::HardwareAttach
        };
        let unit = firemage_trace_context::Unit::new(operation).with_vm(&vm.id);
        unit.run_result(self.attach_raw_usb_once(vm, grant, device, recording))
            .await
    }

    async fn attach_raw_usb_once(
        &self,
        vm: &firemage_orm::vms::Model,
        grant: HardwareGrant,
        device: ObservedDevice,
        recording: bool,
    ) -> Result<Active> {
        ensure!(
            self.is_raw_usb_enabled(),
            "raw USB is disabled in host configuration"
        );
        ensure!(
            self.hardware.enabled.load(Ordering::Acquire) && !self.hardware.cancel.is_cancelled(),
            "hardware runtime is stopped"
        );
        let spec: VmSpec = serde_json::from_str(&vm.spec)?;
        let capability = self.raw_guest_capability(vm, &spec).await;
        ensure!(
            capability.state == firemage_wire::HardwareState::Present,
            "{}",
            capability
                .reason
                .as_deref()
                .unwrap_or("guest raw USB is unavailable")
        );
        self.ensure_raw_vm_current(vm).await?;
        let permit = self
            .hardware
            .raw
            .permits
            .clone()
            .try_acquire_many_owned(2)
            .context("raw USB host attachment capacity exhausted")?;
        let host = self.usb_host().await?;
        self.ensure_raw_physical_admission(&device.key).await?;
        let id = Uuid::new_v4();
        let generation = (id.as_u64_pair().0 & i64::MAX as u64).max(1);
        let pending_claim = self.hardware.claims.pending_raw(&device.key, id)?;
        let prepare_host = {
            let host = host.clone();
            let key = device.key.clone();
            firemage_runtime_host::spawn_blocking_operation(move || host.prepare_usbfs(&key))
                .await?
        };
        let prepared = match prepare_host {
            Ok(prepared) => Arc::new(Mutex::new(prepared)),
            Err(error) => return Err(error),
        };
        let parent = self.raw_worker_parent();
        let boot = host.boot_id();
        let group = Arc::new(
            firemage_runtime_host::spawn_blocking_operation(move || {
                UsbWorkerGroup::create(&parent, boot, id)
            })
            .await??,
        );
        let owner = Arc::new(PhysicalOwner {
            prepared,
            group: Some(group.clone()),
            _permit: Some(permit),
            restored: std::sync::atomic::AtomicBool::new(false),
        });
        let guest = match self
            .prepare_raw_guest(
                vm,
                &spec,
                RawGuestAttachment {
                    attachment: id,
                    generation,
                    devid: device.key.devid(),
                    speed: device.speed,
                },
            )
            .await
        {
            Ok(guest) => guest,
            Err(error) => return Err(error),
        };
        let journal = async {
            self.ensure_raw_vm_current(vm).await?;
            let run = firemage_queries::active_run(self.host.db(), &vm.owner_id, &vm.id)
                .await?
                .map(|run| run.id);
            let record = serde_json::to_value(Journal::new(
                owner
                    .prepared
                    .lock()
                    .map_err(|_| anyhow::anyhow!("USB host device unavailable"))?
                    .saved()
                    .clone(),
                group.identity().clone(),
            ))?;
            firemage_queries::insert_usb_lease(
                self.host.db(),
                firemage_queries::NewUsbLease {
                    id,
                    physical_key: &physical_key(&device.key),
                    owner: &vm.owner_id,
                    vm: &vm.id,
                    grant: grant.id,
                    device: grant.device,
                    run: run.as_deref(),
                    generation,
                    record: &record,
                },
            )
            .await
        }
        .await;
        let row = match journal {
            Ok(row) => row,
            Err(error) => {
                drop(guest);
                let _ = self.detach_raw_guest(vm, &spec, id, generation).await;
                return Err(error);
            }
        };
        // The journal now owns the physical claim even if in-memory registration fails.
        pending_claim.journaled();
        let registered = self
            .hardware
            .raw
            .owners
            .lock()
            .map(|mut owners| {
                owners.insert(id, owner.clone());
            })
            .is_ok();
        if !registered {
            drop(guest);
            let _ = self.detach_raw_guest(vm, &spec, id, generation).await;
            anyhow::bail!("USB recovery owners unavailable");
        }
        let mut active = Active {
            grant,
            row,
            vm: vm.clone(),
            generation,
            key: device.key.clone(),
            alive: Arc::new(AtomicBool::new(true)),
            cancel: self.hardware.cancel.child_token(),
            owner,
            worker: None,
            adapter: None,
            recording,
            counters: Default::default(),
            counts: None,
            sampled_at_ms: chrono::Utc::now().timestamp_millis(),
            // The generation is random per attachment, so the worker labels are unique.
            _logs: ["usbfs", "raw-usb"].map(|kind| {
                firemage_logging::WorkerVms::bind(
                    kind,
                    generation.to_string(),
                    firemage_vm_log_layer::VmLogSource::Hardware,
                    [&vm.id],
                )
            }),
        };
        let result = async {
            self.ensure_raw_physical_admission(&device.key).await?;
            let prepared = active.owner.prepared.clone();
            let observed = firemage_runtime_host::spawn_blocking_operation(move || {
                prepared
                    .lock()
                    .map_err(|_| anyhow::anyhow!("USB host device unavailable"))?
                    .takeover()
            })
            .await??;
            self.persist_raw_lease(&mut active, "pending", None).await?;
            self.ensure_raw_vm_current(vm).await?;
            self.start_raw_workers(&mut active, device, host, guest, observed)
                .await?;
            self.ensure_raw_vm_current(vm).await?;
            ensure!(
                !active.cancel.is_cancelled(),
                "raw USB transport stopped during attachment"
            );
            self.persist_raw_lease(&mut active, "attached", None)
                .await?;
            ensure!(
                !active.cancel.is_cancelled(),
                "raw USB transport stopped during attachment"
            );
            self.raw_opened(&mut active).await?;
            anyhow::Ok(())
        }
        .await;
        if let Err(error) = result {
            let _ = self.cleanup_raw_usb(active).await;
            return Err(error);
        }
        Ok(active)
    }
}
