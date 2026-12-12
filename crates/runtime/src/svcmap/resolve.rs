use crate::Runtime;
use crate::state_lock::StateLock;
use firemage_runtime_svcmap::Target;
use firemage_wire::{ServiceMapDefinition, VmSpec};
use std::collections::BTreeMap;
use tokio_util::sync::CancellationToken;

impl Runtime {
    pub(super) async fn service_targets(
        &self,
        owner: &str,
        id: &str,
        definition: &ServiceMapDefinition,
    ) -> anyhow::Result<BTreeMap<String, Target>> {
        let mut targets = BTreeMap::new();
        for reference in firemage_queries::service_map_references(&self.db, owner, id).await? {
            let vm = firemage_queries::vm(&self.db, owner, &reference.vm_id).await?;
            if self.is_egress_recovery_pending(&vm)
                || vm.state != "running"
                || self
                    .services
                    .blocked_vms
                    .lock_checked("service blocked VMs")?
                    .contains(&vm.id)
            {
                continue;
            }
            let spec: VmSpec = serde_json::from_str(&vm.spec)?;
            self.ensure_runtime_network_identity(&vm, &spec).await?;
            let (Some(pid), Some(process_start)) = (vm.pid, vm.process_start) else {
                continue;
            };
            if !firemage_runtime_process::is_alive(pid, &process_start) {
                continue;
            }
            let Some(network) = &spec.network else {
                continue;
            };
            let route = definition
                .routes
                .iter()
                .find(|route| route.id == reference.route_id)
                .ok_or_else(|| firemage_errors::conflict!("service route missing"))?;
            let network_row = firemage_queries::network(&self.db, owner, &network.network).await?;
            let network_definition: firemage_wire::NetworkSpec =
                serde_json::from_str(&network_row.spec)?;
            let identity = network_definition.identity(network)?;
            let pair = match route.guest_family {
                firemage_wire::GuestFamily::Auto => Some(identity.primary()),
                firemage_wire::GuestFamily::Ipv4 => identity.for_ipv6(false),
                firemage_wire::GuestFamily::Ipv6 => identity.for_ipv6(true),
            }
            .ok_or_else(|| {
                firemage_errors::invalid!("service guest address family is not enabled on the VM")
            })?;
            let run = firemage_queries::active_run(&self.db, owner, &reference.vm_id).await?;
            if spec.kind().is_job() && run.is_none() {
                continue;
            }
            targets.insert(
                route.id.clone(),
                Target {
                    cancel: CancellationToken::new(),
                    tasks: tokio_util::task::TaskTracker::new(),
                    vm_id: reference.vm_id,
                    run_id: run.map(|run| run.id),
                    pid,
                    process_start,
                    gateway: pair.gateway(),
                    address: pair.guest(),
                    port: route.guest_port,
                },
            );
        }
        Ok(targets)
    }
}
