use crate::Core;
use firemage_egress_proxy::EgressManager;
use firemage_wire::{EgressPolicy, VmSpec};

/// The egress policy a VM runs with, composed by the runtime from its catalog, and the runtime's
/// egress manager.
#[async_trait::async_trait]
pub trait Egress: Core {
    async fn effective_egress(
        &self,
        owner: &str,
        spec: &VmSpec,
    ) -> anyhow::Result<Option<EgressPolicy>>;
    /// The VM's own egress configuration, without any live overlay.
    async fn configured_egress(
        &self,
        owner: &str,
        spec: &VmSpec,
    ) -> anyhow::Result<Option<EgressPolicy>>;
    /// The egress manager, started on first use.
    async fn egress(&self) -> anyhow::Result<&EgressManager>;
    /// The egress manager only if something already started it.
    fn started_egress(&self) -> Option<&EgressManager>;
}
