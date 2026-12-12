use crate::Runtime;
use firemage_wire::{NetworkSpec, VmSpec};

impl Runtime {
    /// Rejects a gateway that is already a VM's address or another network's host-only
    /// endpoint. Networks may share a subnet; each gateway lives on per-VM TAPs.
    pub(super) async fn ensure_gateway_unassigned(&self, spec: &NetworkSpec) -> anyhow::Result<()> {
        for row in firemage_queries::vms(&self.db, None).await? {
            let vm: VmSpec = serde_json::from_str(&row.spec)?;
            firemage_errors::ensure_state!(
                vm.network.is_none_or(|net| net
                    .addresses()
                    .iter()
                    .all(|address| !spec.gateways().contains(address))),
                "gateway is already assigned to VM {}",
                vm.name
            );
        }
        for row in firemage_queries::all_networks(&self.db).await? {
            let net: NetworkSpec = serde_json::from_str(&row.spec)?;
            firemage_errors::ensure_state!(
                net.name == spec.name
                    || net
                        .policy
                        .host_addresses()
                        .iter()
                        .all(|address| !spec.gateways().contains(address)),
                "gateway is the host-only endpoint of network {}",
                net.name
            );
        }
        Ok(())
    }
}
