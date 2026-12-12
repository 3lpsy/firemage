use crate::HardwareBroker;
use anyhow::Context;
use firemage_wire::{NetworkSpec, VmSpec};
use tracing::Instrument;

impl HardwareBroker<'_> {
    /// Remove stale gateway leases before a surviving VM can receive fresh hardware authority.
    pub async fn recover_hardware(&self) -> anyhow::Result<()> {
        let _egress = self.host.lock("egress-catalog").await;
        let _catalog = self.host.lock("hardware-catalog").await;
        self.recover_raw_usb().await?;
        for vm in firemage_queries::vms(self.host.db(), None).await? {
            if firemage_queries::hardware_row(self.host.db(), &vm.id)
                .await?
                .is_none()
            {
                continue;
            }
            let _vm = self.host.lock(&vm.id).await;
            let span = firemage_vm_log_layer::vm_span!(vm.id, Hardware);
            self.recover_hardware_vm(&vm).instrument(span).await?;
        }
        self.activate_hardware().await
    }

    // Callers hold the egress, hardware catalog and VM locks.
    async fn recover_hardware_vm(&self, vm: &firemage_orm::vms::Model) -> anyhow::Result<()> {
        let vm = vm.clone();
        // A fenced VM keeps its marker and cause; reconciliation returns hardware after repair.
        if self.host.is_egress_recovery_pending(&vm) {
            if let Err(error) = self.stop_hardware_vm(&vm.id).await {
                tracing::warn!(vm = %vm.id, error = %format_args!("{error:#}"), "hardware recovery failed");
            }
            return Ok(());
        }
        let result = async {
            self.stop_hardware_vm(&vm.id).await?;
            let spec: VmSpec = serde_json::from_str(&vm.spec)?;
            if spec.network.is_none() {
                let row = self.current_hardware_owner(&vm).await?;
                let desired: firemage_wire::HardwareGrants = row
                    .map(|row| serde_json::from_str(&row.desired))
                    .transpose()?
                    .unwrap_or_default();
                anyhow::ensure!(
                    !desired
                        .grants
                        .iter()
                        .any(|grant| grant.access.is_network_service()),
                    "hardware requires a managed network"
                );
                return Ok(());
            }
            if matches!(vm.state.as_str(), "running" | "paused" | "ready") {
                let (pid, start) = vm
                    .pid
                    .zip(vm.process_start.as_deref())
                    .context("hardware VM process is unverified")?;
                anyhow::ensure!(
                    firemage_runtime_process::is_alive(pid, start),
                    "hardware VM process exited"
                );
                let actual = firemage_runtime_process::from_socket(&vm.socket).await?;
                anyhow::ensure!(
                    actual.0 == pid && actual.1 == start,
                    "hardware VM process identity changed"
                );
                self.host
                    .ensure_runtime_network_identity(&vm, &spec)
                    .await?;
                let attachment = spec
                    .network
                    .as_ref()
                    .context("hardware requires a managed network")?;
                let network: NetworkSpec = serde_json::from_str(
                    &firemage_queries::network(self.host.db(), &vm.owner_id, &attachment.network)
                        .await?
                        .spec,
                )?;
                let ports = self
                    .host
                    .effective_egress(&vm.owner_id, &spec)
                    .await?
                    .map(|policy| policy.ports())
                    .unwrap_or_default();
                firemage_network::replace_rules(&[firemage_network::RulesReplacement {
                    routing: self.host.network_routing()?,
                    id: vm.id.clone(),
                    network,
                    attachment: attachment.clone(),
                    ports,
                    monitor: self.host.monitor_rules_for_replace(&vm.id).await,
                }])
                .await?;
                firemage_network::replace_broker_ports(&vm.id, Vec::new()).await?;
            }
            anyhow::Ok(())
        }
        .await;
        if let Err(error) = &result {
            tracing::warn!(vm = %vm.id, error = %format_args!("{error:#}"), "hardware recovery failed");
            let _ = self.host.mark_egress_pending(&vm.id);
            self.host
                .fence_failed_network_update(std::slice::from_ref(&vm))
                .await;
            if let Some(row) = self.current_hardware_owner(&vm).await? {
                firemage_queries::finish_hardware_update(self.host.db(), &vm.owner_id, &vm.id, row.generation,
                    Some("Hardware network recovery failed; repair the host network and restart the VM.")).await?;
            }
        } else {
            self.reconcile_hardware_vm(&vm).await;
        }
        Ok(())
    }
}
