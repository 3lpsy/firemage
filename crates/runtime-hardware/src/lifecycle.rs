use crate::HardwareBroker;
use anyhow::Context;
use firemage_wire::{HardwareEndpoints, HardwareGrants, NetworkSpec, VmSpec};
use std::sync::atomic::Ordering;
use tracing::Instrument;

/// Hardware reconcile errors per VM, for log-on-change.
static RECONCILE: std::sync::LazyLock<firemage_logging::Dedup<String>> =
    std::sync::LazyLock::new(firemage_logging::Dedup::default);

impl HardwareBroker<'_> {
    pub(super) async fn current_hardware_owner(
        &self,
        vm: &firemage_orm::vms::Model,
    ) -> anyhow::Result<Option<firemage_orm::vm_hardware::Model>> {
        let Some(row) = firemage_queries::hardware_row(self.host.db(), &vm.id).await? else {
            return Ok(None);
        };
        if row.owner_id == vm.owner_id {
            return Ok(Some(row));
        }
        self.stop_hardware_vm(&vm.id).await?;
        self.forget_hardware_counts(&vm.id).await;
        Ok(Some(
            firemage_queries::reset_hardware_owner(self.host.db(), &vm.owner_id, &vm.id).await?,
        ))
    }

    pub async fn forget_hardware_counts(&self, id: &str) {
        self.forget_raw_feedback(id);
        self.forget_guest_environment(id);
        self.hardware.counts.lock().await.remove(id);
        if let Ok(mut counts) = self.hardware.device_counts.lock() {
            counts.retain(|(vm, _), _| vm != id);
        }
    }

    pub async fn hardware_vm_started(&self, vm: &firemage_orm::vms::Model) {
        self.reconcile_hardware_vm(vm).await;
    }

    pub(super) async fn reconcile_hardware_vm(&self, vm: &firemage_orm::vms::Model) {
        self.reconcile_hardware_vm_once(vm)
            .instrument(firemage_vm_log_layer::vm_span!(vm.id, Hardware))
            .await;
    }

    async fn reconcile_hardware_vm_once(&self, vm: &firemage_orm::vms::Model) {
        let desired = match self.current_hardware_owner(vm).await {
            Ok(Some(row)) => serde_json::from_str::<HardwareGrants>(&row.desired),
            Ok(None) => Ok(HardwareGrants::default()),
            Err(_) => return,
        };
        let Ok(desired) = desired else {
            return;
        };
        if desired.ensure_valid().is_err() {
            return;
        }
        let retired = self.retire_raw_usb(vm, &desired).await;
        let services = self.reconcile_hardware_inner(vm).await;
        if services.is_err() {
            let _ = self.stop_hardware_services(&vm.id).await;
        }
        let raw = self.reconcile_raw_usb(vm, &desired).await;
        let error = super::status::combined(services, retired, raw);
        // Runs every second; logs when the reason changes and once on recovery.
        match &error {
            Some(text) if RECONCILE.is_new(&vm.id, text) => {
                tracing::warn!(vm = %vm.id, error = %text, "hardware reconcile failed");
            }
            None if RECONCILE.is_cleared(&vm.id) => {
                tracing::info!(vm = %vm.id, "hardware reconcile recovered");
            }
            _ => {}
        }
        let Ok(row) = firemage_queries::vm_hardware(self.host.db(), &vm.owner_id, &vm.id).await
        else {
            return;
        };
        if let Some(row) = &row {
            let _ = firemage_queries::finish_hardware_update(
                self.host.db(),
                &vm.owner_id,
                &vm.id,
                row.generation,
                error.as_deref(),
            )
            .await;
        }
        self.offer_guest_environment(vm, row.as_ref(), false);
    }

    async fn reconcile_hardware_inner(
        &self,
        vm: &firemage_orm::vms::Model,
    ) -> anyhow::Result<Option<&'static str>> {
        let Some(row) = self.current_hardware_owner(vm).await? else {
            return Ok(None);
        };
        let mut desired: HardwareGrants = serde_json::from_str(&row.desired)?;
        desired
            .grants
            .retain(|grant| grant.access.is_network_service());
        desired.ensure_valid()?;
        if vm.state != "running" || desired.grants.is_empty() {
            self.stop_hardware_services(&vm.id).await?;
            firemage_queries::finish_hardware_update(
                self.host.db(),
                &vm.owner_id,
                &vm.id,
                row.generation,
                None,
            )
            .await?;
            return Ok(None);
        }
        anyhow::ensure!(
            self.hardware.enabled.load(Ordering::Acquire) && !self.hardware.cancel.is_cancelled(),
            "hardware runtime is stopped"
        );
        self.host.ensure_no_pending_update(&vm.id)?;
        anyhow::ensure!(
            !self.host.is_egress_recovery_pending(vm),
            "hardware waits for network recovery"
        );
        let spec: VmSpec = serde_json::from_str(&vm.spec)?;
        self.host.ensure_runtime_network_identity(vm, &spec).await?;
        self.ensure_hardware_spec(&vm.id, &vm.owner_id, &spec)
            .await?;
        let (pid, process_start) = vm
            .pid
            .zip(vm.process_start.as_deref())
            .context("hardware VM process is unverified")?;
        anyhow::ensure!(
            firemage_runtime_process::is_alive(pid, process_start),
            "hardware VM process exited"
        );
        let actual = firemage_runtime_process::from_socket(&vm.socket).await?;
        anyhow::ensure!(
            actual.0 == pid && actual.1 == process_start,
            "hardware VM process identity changed"
        );
        let attachment = spec
            .network
            .as_ref()
            .context("hardware requires a managed network")?;
        let network: NetworkSpec = serde_json::from_str(
            &firemage_queries::network(self.host.db(), &vm.owner_id, &attachment.network)
                .await?
                .spec,
        )?;
        let identity = network.identity(attachment)?;
        let endpoints: HardwareEndpoints = serde_json::from_str(&row.endpoints)?;
        endpoints.ensure_valid()?;
        let run = firemage_queries::active_run(self.host.db(), &vm.owner_id, &vm.id)
            .await?
            .map(|run| run.id);
        let resolved = self.resolve_hardware(&vm.owner_id, &desired.grants).await?;
        let observations = resolved.observations();
        let reused = {
            let mut sessions = self.hardware.sessions.lock().await;
            if let Some(active) = sessions.get_mut(&vm.id) {
                let same = active.owner == vm.owner_id
                    && active.pid == pid
                    && active.process_start == process_start
                    && active.run == run
                    && active.identity == identity
                    && active.endpoints == endpoints
                    && active.grants == desired.grants
                    && active.observations == observations
                    && active.workers.iter().all(|worker| worker.is_running())
                    && active
                        .usbmuxd
                        .as_ref()
                        .is_none_or(|authority| authority.ensure_current().is_ok())
                    && active
                        .bluetooth
                        .as_ref()
                        .is_none_or(|authority| authority.ensure_current().is_ok());
                if same {
                    active.recording.store(desired.recording, Ordering::Release);
                }
                same
            } else {
                false
            }
        };
        let unavailable = resolved
            .unavailable
            .then_some("One or more granted devices are disconnected or unavailable.");
        if reused {
            return Ok(unavailable);
        }
        self.stop_hardware_services(&vm.id).await?;
        let row = firemage_queries::begin_hardware_generation(
            self.host.db(),
            &vm.owner_id,
            &vm.id,
            row.generation,
        )
        .await?;
        let active = self
            .start_hardware_generation(vm, &row, &desired, endpoints, identity, run, resolved)
            .await?;
        self.hardware
            .sessions
            .lock()
            .await
            .insert(vm.id.clone(), active);
        Ok(unavailable)
    }

    pub(super) async fn reconcile_hardware_all(&self) {
        let Some(_egress) = self.host.try_lock("egress-catalog").await else {
            return;
        };
        let Some(_catalog) = self.host.try_lock("hardware-catalog").await else {
            return;
        };
        let _ = self.retry_raw_recovery().await;
        let Ok(vms) = firemage_queries::vms(self.host.db(), None).await else {
            return;
        };
        for vm in vms {
            let Some(_vm) = self.host.try_lock(&vm.id).await else {
                continue;
            };
            self.reconcile_hardware_vm(&vm).await;
        }
    }
}
