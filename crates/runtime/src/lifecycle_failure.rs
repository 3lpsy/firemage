use crate::Runtime;
use firemage_firecracker::Firecracker;
use firemage_wire::VmSpec;

impl Runtime {
    /// Logs a failed action and cleans up after it: a failed launch stops the VMM and marks the
    /// VM failed, a failed pause or resume records the state the VMM reports.
    pub(crate) async fn record_action_failure(
        &self,
        mut row: firemage_orm::vms::Model,
        label: &str,
        transition: Option<&str>,
        fc: &Firecracker,
        error: &anyhow::Error,
    ) -> anyhow::Result<()> {
        let (id, owner) = (row.id.clone(), row.owner_id.clone());
        let id = id.as_str();
        // A refused precondition is the caller's mistake; a failed launch or transition is not.
        if row.state == "starting" || transition.is_some() {
            tracing::warn!(vm = id, owner, action = label, state = %row.state, error = %format_args!("{error:#}"), "vm action failed");
        } else {
            tracing::debug!(vm = id, action = label, error = %format_args!("{error:#}"), "vm action refused");
        }
        let failed_start = row.state == "starting";
        if failed_start {
            // Preserve cleanup before reaping or fencing can wait. Never replace identity from a stale row.
            match firemage_queries::vm(&self.db, &owner, id).await {
                Ok(current) => {
                    row = current;
                    if let Err(cleanup) = self.save_start_pending(&row).await {
                        tracing::warn!(vm = id, error = %format_args!("{cleanup:#}"), "failed to persist start cleanup marker");
                    }
                    match self
                        .set_state(row.clone(), "starting", Some(error.to_string()), row.pid)
                        .await
                    {
                        Ok(current) => row = current,
                        Err(cleanup) => {
                            tracing::warn!(vm = id, error = %format_args!("{cleanup:#}"), "failed to persist start cleanup state");
                        }
                    }
                }
                Err(cleanup) => {
                    tracing::warn!(vm = id, error = %format_args!("{cleanup:#}"), "failed to refresh VM identity before cleanup");
                }
            }
        }
        if let Ok(spec) = serde_json::from_str::<VmSpec>(&row.spec) {
            for attachment in spec.mounts {
                if let Err(cleanup) = self.reap_idle_mount_worker(&attachment.mount_id).await {
                    tracing::warn!(vm = id, mount = %attachment.mount_id, error = %format_args!("{cleanup:#}"), "mount worker reap failed");
                }
            }
        }
        if failed_start {
            let stopped = match self.stop_process(&row).await {
                Ok(()) => true,
                Err(cleanup) => {
                    tracing::warn!(vm = id, error = %format_args!("{cleanup:#}"), "failed VM could not be stopped");
                    false
                }
            };
            if stopped {
                self.unregister_egress(id).await;
                let _ = self.teardown_network(id).await;
                if let Err(cleanup) = self.cleanup_cgroup(&row).await {
                    tracing::warn!(vm = id, error = %format_args!("{cleanup:#}"), "failed VM cgroup cleanup failed");
                }
            }
            let pid = if stopped { None } else { row.pid };
            // Retain cleanup intent when Stop fails so recovery cannot adopt this failed Start.
            self.set_state(
                row,
                if stopped { "failed" } else { "starting" },
                Some(error.to_string()),
                pid,
            )
            .await?;
            if stopped && let Err(cleanup) = self.clear_start_pending(id) {
                tracing::warn!(vm = id, error = %format_args!("{cleanup:#}"), "failed to retire start cleanup marker");
            }
        } else if let Some(action) = transition {
            self.record_failed_transition(row, fc, action, error)
                .await?;
        }
        if let Ok(current) = firemage_queries::vm(&self.db, &owner, id).await {
            let _ = self.services_vm_started(&current).await;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "tests/lifecycle_failure_tests.rs"]
mod tests;
