mod delivery;
mod intent;
use crate::Runtime;
use firemage_firecracker::Firecracker;
use firemage_wire::{VmShutdownOperation, VmShutdownPhase};
use intent::ShutdownRun;

impl Runtime {
    /// The VM lock serializes delivery; uncertain delivery is retained without resending.
    pub(crate) async fn request_shutdown(
        &self,
        row: &firemage_orm::vms::Model,
        fc: &Firecracker,
    ) -> anyhow::Result<()> {
        if self.shutdown_operation(row)?.is_some() {
            return Ok(());
        }
        firemage_errors::ensure_state!(row.state == "running", "VM must be running");
        self.ensure_no_pending_update(&row.id)?;
        firemage_errors::ensure_state!(
            !self.pending_stop_ids()?.contains(&row.id),
            "VM Stop is in progress"
        );
        firemage_errors::ensure_state!(fc.state().await? == "Running", "VM must be running");
        let route = delivery::Route::select(self, row).await;
        let mut current = ShutdownRun::new(row)?;
        let operation = VmShutdownOperation {
            id: uuid::Uuid::new_v4().to_string(),
            requested_at_ms: Some(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_millis()
                    .try_into()?,
            ),
            phase: VmShutdownPhase::Unconfirmed,
        };
        current.operation = Some(operation.clone());
        let path = self.directory(&row.id).join("shutdown-request.json");
        crate::edit::durable_write(&path, &serde_json::to_vec(&current)?)?;
        match route.deliver(self, row, fc).await {
            Ok(()) => {}
            Err(delivery::Failure::Unconfirmed(error)) => {
                tracing::warn!(vm=%row.id, operation=%operation.id,
                    route=route.name(), error=%format_args!("{error:#}"),
                    "guest shutdown delivery unconfirmed; request will not be resent");
                return Err(firemage_errors::upstream!(
                    "Shutdown delivery is unconfirmed; refresh to observe the VM or use Force Stop: {error:#}"
                ));
            }
            Err(delivery::Failure::Rejected(error)) => {
                intent::remove_attempt(&path, &current)?;
                anyhow::bail!(error);
            }
        }
        let mut accepted = current.clone();
        accepted.operation = Some(VmShutdownOperation {
            phase: VmShutdownPhase::Accepted,
            ..operation.clone()
        });
        intent::replace_attempt(&path, &current, &accepted)?;
        tracing::info!(vm=%row.id, operation=%operation.id,
            route=route.name(), "guest shutdown requested; waiting for workload exit and final mount synchronization");
        Ok(())
    }
}
