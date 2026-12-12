use crate::HardwareBroker;
use firemage_wire::{EgressPolicy, HardwareEndpoints, HardwareGrants, VmSpec};
use std::collections::BTreeSet;

impl HardwareBroker<'_> {
    pub async fn ensure_hardware_ports(
        &self,
        id: &str,
        policy: Option<&EgressPolicy>,
    ) -> anyhow::Result<()> {
        let Some(row) = firemage_queries::hardware_row(self.host.db(), id).await? else {
            return Ok(());
        };
        let endpoints: HardwareEndpoints = serde_json::from_str(&row.endpoints)?;
        let ports = policy.map(EgressPolicy::ports).unwrap_or_default();
        firemage_errors::ensure_state!(
            endpoints.ports().all(|port| !ports.contains(&port)),
            "egress listener conflicts with a reserved hardware endpoint"
        );
        Ok(())
    }

    pub async fn ensure_hardware_spec(
        &self,
        id: &str,
        owner: &str,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        if firemage_queries::hardware_row(self.host.db(), id)
            .await?
            .is_none()
        {
            return Ok(());
        }
        let policy = self.host.configured_egress(owner, spec).await?;
        self.ensure_hardware_ports(id, policy.as_ref()).await?;
        if let Some(row) = firemage_queries::vm_hardware(self.host.db(), owner, id).await? {
            let grants: HardwareGrants = serde_json::from_str(&row.desired)?;
            anyhow::ensure!(
                !grants
                    .grants
                    .iter()
                    .any(|grant| grant.access == firemage_wire::HardwareAccess::RawUsb)
                    || spec.is_provisioned(),
                "Raw USB requires the guest agent. Enable Guest agent or remove the raw USB grants before saving or starting the VM."
            );
            anyhow::ensure!(
                grants.grants.is_empty()
                    || (spec.socket.is_none()
                        && spec.security.mode != firemage_wire::IsolationMode::External),
                "attached hardware requires a managed VM"
            );
            anyhow::ensure!(
                !grants
                    .grants
                    .iter()
                    .any(|grant| grant.access.is_network_service())
                    || (spec.network.is_some()
                        && spec.socket.is_none()
                        && spec.security.mode != firemage_wire::IsolationMode::External),
                "attached hardware requires a managed network interface"
            );
        }
        Ok(())
    }

    pub(super) async fn reserve_hardware_endpoints(
        &self,
        previous: HardwareEndpoints,
        desired: &HardwareGrants,
    ) -> anyhow::Result<HardwareEndpoints> {
        previous.ensure_valid()?;
        let needs_port = desired.grants.iter().any(|grant| {
            grant.access.is_network_service() && previous.port(grant.access.method()).is_none()
        });
        if !needs_port {
            return Ok(previous);
        }
        let mut used = BTreeSet::from([firemage_network_types::CREDENTIAL_BROKER_PORT]);
        for vm in firemage_queries::vms(self.host.db(), None).await? {
            if let Some(row) = firemage_queries::hardware_row(self.host.db(), &vm.id).await? {
                used.extend(serde_json::from_str::<HardwareEndpoints>(&row.endpoints)?.ports());
            }
            let spec: VmSpec = serde_json::from_str(&vm.spec)?;
            if let Some(policy) = self.host.configured_egress(&vm.owner_id, &spec).await? {
                used.extend(policy.ports());
            }
        }
        let mut endpoints = previous;
        for method in firemage_wire::HardwareMethod::network_services() {
            if !desired
                .grants
                .iter()
                .any(|grant| grant.access.method() == method)
            {
                continue;
            }
            let Some(slot @ None) = endpoints.port_mut(method) else {
                continue;
            };
            let port = (20000..60000)
                .find(|port| !used.contains(port))
                .ok_or_else(|| anyhow::anyhow!("hardware endpoint capacity exhausted"))?;
            used.insert(port);
            *slot = Some(port);
        }
        endpoints.ensure_valid()?;
        Ok(endpoints)
    }
}
