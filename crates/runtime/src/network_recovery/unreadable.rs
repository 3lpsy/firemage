use super::Unreadable;
use crate::Runtime;
use firemage_wire::VmSpec;

impl Runtime {
    /// Bounds how long a VM in `unknown` keeps a network nothing re-verifies: each periodic pass
    /// counts on the admission grace, then the network is fenced with a cause that heals once
    /// the VMM answers. The fence never stops the VMM. True when this pass fenced it.
    pub(crate) async fn is_unreadable_vmm_fenced(
        &self,
        row: &firemage_orm::vms::Model,
    ) -> anyhow::Result<bool> {
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        // The VMs network admission checks, unless already fenced.
        if spec.network.is_none()
            || spec.socket.is_some()
            || spec.security.mode == firemage_wire::IsolationMode::External
            || self.is_egress_recovery_pending(row)
        {
            return Ok(false);
        }
        let error = anyhow::Error::new(Unreadable);
        if self.is_admission_grace_open(row, &error) {
            return Ok(false);
        }
        self.quarantine_network(row, &error).await?;
        Ok(true)
    }
}
