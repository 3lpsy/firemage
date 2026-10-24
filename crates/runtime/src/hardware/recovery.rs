use crate::Runtime;
use anyhow::Context;
use firemage_wire::{NetworkSpec, VmSpec};

impl Runtime {
    /// Remove stale gateway leases before a surviving VM can receive fresh hardware authority.
    pub async fn recover_hardware(&self) -> anyhow::Result<()> {
        let _egress = self.lock("egress-catalog").await;
        let _catalog = self.lock("hardware-catalog").await;
        self.recover_raw_usb().await?;
        for vm in firemage_queries::vms(&self.db, None).await? {
            if firemage_queries::hardware_row(&self.db, &vm.id)
                .await?
                .is_none()
            {
                continue;
            }
            let _vm = self.lock(&vm.id).await;
            let result = async {
                self.stop_hardware_vm(&vm.id).await?;
                anyhow::ensure!(
                    !self.is_egress_recovery_pending(&vm),
                    "hardware waits for network recovery"
                );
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
                        crate::process::is_alive(pid, start),
                        "hardware VM process exited"
                    );
                    let actual = crate::process::from_socket(&vm.socket).await?;
                    anyhow::ensure!(
                        actual.0 == pid && actual.1 == start,
                        "hardware VM process identity changed"
                    );
                    self.ensure_runtime_network_identity(&vm, &spec).await?;
                    let attachment = spec
                        .network
                        .as_ref()
                        .context("hardware requires a managed network")?;
                    let network: NetworkSpec = serde_json::from_str(
                        &firemage_queries::network(&self.db, &vm.owner_id, &attachment.network)
                            .await?
                            .spec,
                    )?;
                    let ports = self
                        .effective_egress(&vm.owner_id, &spec)
                        .await?
                        .map(|policy| policy.ports())
                        .unwrap_or_default();
                    firemage_network::replace_rules(&[firemage_network::RulesReplacement {
                        routing: self.network_routing()?,
                        id: vm.id.clone(),
                        network,
                        attachment: attachment.clone(),
                        ports,
                        monitor: self.monitor_rules_for_replace(&vm.id).await,
                    }])
                    .await?;
                    firemage_network::replace_broker_ports(&vm.id, Vec::new()).await?;
                }
                anyhow::Ok(())
            }
            .await;
            if let Err(error) = &result {
                tracing::warn!(vm = %vm.id, error = %format_args!("{error:#}"), "hardware recovery failed");
                let _ = self.mark_egress_pending(&vm.id);
                self.fence_failed_network_update(std::slice::from_ref(&vm))
                    .await;
                if let Some(row) = self.current_hardware_owner(&vm).await? {
                    firemage_queries::finish_hardware_update(&self.db, &vm.owner_id, &vm.id, row.generation,
                        Some("Hardware network recovery failed; repair the host network and restart the VM.")).await?;
                }
            } else {
                self.reconcile_hardware_vm(&vm).await;
            }
        }
        self.activate_hardware().await
    }
}
