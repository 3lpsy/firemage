use crate::Runtime;
use firemage_wire::VmSpec;
use std::collections::HashMap;

/// VM attachments per network id among the VMs one caller may see.
pub(super) struct Usage(HashMap<String, u64>);

impl Usage {
    pub(super) fn count(&self, network: &str) -> u64 {
        self.0.get(network).copied().unwrap_or_default()
    }
}

impl Runtime {
    /// Counts attachments over `owner`'s VMs, or every VM for `None`, the administrator view.
    pub(super) async fn network_usage(&self, owner: Option<&str>) -> anyhow::Result<Usage> {
        let mut counts = HashMap::new();
        for vm in firemage_queries::vms(&self.db, owner).await? {
            let spec: VmSpec = serde_json::from_str(&vm.spec)?;
            if let Some(attachment) = spec.network {
                *counts.entry(attachment.network).or_default() += 1;
            }
        }
        Ok(Usage(counts))
    }
}
