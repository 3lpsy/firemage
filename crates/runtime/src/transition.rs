use crate::Runtime;
use firemage_firecracker::Firecracker;
use firemage_wire::VmSpec;
use serde_json::json;

// Pause and resume keep the row's state until they land, so a failure never reads as a failed
// launch; the error path records the VMM's real state instead.
impl Runtime {
    pub(crate) async fn pause_vm(
        &self,
        row: &firemage_orm::vms::Model,
        fc: &Firecracker,
    ) -> anyhow::Result<()> {
        firemage_errors::ensure_state!(fc.state().await? == "Running", "VM must be running");
        self.services_vm_stopped(&row.id).await;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        self.mounts_pause(row, &spec).await?;
        fc.call("PATCH", "/vm", json!({"state":"Paused"})).await?;
        tracing::info!(vm = %row.id, log_source = "snapshot", "vm paused");
        Ok(())
    }

    pub(crate) async fn resume_vm(
        &self,
        row: &firemage_orm::vms::Model,
        fc: &Firecracker,
    ) -> anyhow::Result<()> {
        firemage_errors::ensure_state!(fc.state().await? == "Paused", "VM must be paused");
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        self.ensure_mounts_frozen(&row.id, &spec)?;
        self.mounts_preflight(&row.owner_id, &row.id, &spec).await?;
        self.services_preflight(&row.owner_id, &spec).await?;
        fc.call("PATCH", "/vm", json!({"state":"Resumed"})).await?;
        tracing::info!(vm = %row.id, log_source = "snapshot", "vm resumed");
        self.mounts_start(row, &spec, crate::mounts::StartMode::Restore)
            .await?;
        Ok(())
    }

    /// Records a failed pause or resume on the VMM's observed state; the VMM keeps running.
    /// Detached mounts are reattached by the next refresh.
    pub(crate) async fn record_failed_transition(
        &self,
        row: firemage_orm::vms::Model,
        fc: &Firecracker,
        action: &str,
        error: &anyhow::Error,
    ) -> anyhow::Result<()> {
        let (row, state) = match fc.state().await.as_deref() {
            Ok("Running") => (row, "running".to_owned()),
            Ok("Paused") => (row, "paused".to_owned()),
            _ => {
                let row = self.refresh(row).await?;
                let state = row.state.clone();
                (row, state)
            }
        };
        let pid = row.pid;
        let message = format!("{action} failed: {error:#}");
        tracing::warn!(vm = %row.id, log_source = "snapshot", action, state = %state, error = %format_args!("{error:#}"), "vm transition failed");
        self.set_state(row, &state, Some(message), pid).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
