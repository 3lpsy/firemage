use crate::Core;
use firemage_orm::{networks, vms};
use firemage_wire::VmSpec;

/// Network definitions, routing and the network admission state of a VM.
#[async_trait::async_trait]
pub trait Networks: Core {
    fn network_routing(&self) -> anyhow::Result<firemage_network::RoutingContext>;
    /// A network by id or name; `None` searches every owner.
    async fn network_row(&self, owner: Option<&str>, name: &str)
    -> anyhow::Result<networks::Model>;
    async fn ensure_runtime_network_identity(
        &self,
        row: &vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()>;
    fn is_egress_recovery_pending(&self, row: &vms::Model) -> bool;
    /// Leaves the durable marker that the VM's egress must be recovered before it is trusted.
    fn mark_egress_pending(&self, id: &str) -> anyhow::Result<()>;
    /// Fences each VM whose network update failed part way.
    async fn fence_failed_network_update(&self, rows: &[vms::Model]);
    /// The monitoring rules a network replacement keeps for the VM's live capture.
    async fn monitor_rules_for_replace(&self, id: &str) -> Option<firemage_network::MonitorRules>;
}
