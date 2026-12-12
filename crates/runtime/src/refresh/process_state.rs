use crate::Runtime;
use crate::state_lock::StateLock;
use firemage_wire::VmSpec;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

/// Stopped rows a periodic pass has already cleaned up while stopped, so an identical row
/// needs no repeat. Lost on restart, so each process cleans every stopped VM once.
#[derive(Clone, Default)]
pub(crate) struct SettledStops(Arc<Mutex<HashMap<String, firemage_orm::vms::Model>>>);

impl SettledStops {
    pub(crate) fn is_settled(&self, row: &firemage_orm::vms::Model) -> bool {
        self.0.lock_or_reset_cache().get(&row.id) == Some(row)
    }

    pub(super) fn settle(&self, row: &firemage_orm::vms::Model) {
        self.0
            .lock_or_reset_cache()
            .insert(row.id.clone(), row.clone());
    }

    pub(crate) fn forget(&self, id: &str) {
        self.0.lock_or_reset_cache().remove(id);
    }
}

impl Runtime {
    pub(crate) async fn is_process_stopped(
        &self,
        row: &firemage_orm::vms::Model,
    ) -> anyhow::Result<bool> {
        let mut children = self.children.lock().await;
        if let Some(child) = children.get_mut(&row.id) {
            if child.try_wait()?.is_some() {
                children.remove(&row.id);
                return Ok(true);
            }
            return Ok(false);
        }
        Ok(row
            .pid
            .zip(row.process_start.as_deref())
            .is_some_and(|(pid, start)| !firemage_runtime_process::is_alive(pid, start)))
    }

    /// Stops an interrupted Start, including a booted VMM whose workload was never admitted.
    pub(super) async fn record_interrupted_start(
        &self,
        mut row: firemage_orm::vms::Model,
    ) -> anyhow::Result<firemage_orm::vms::Model> {
        // Starting survives the separate run-finalization and VM-state writes below.
        if row.state != "starting" {
            match self
                .set_state(row.clone(), "starting", row.error.clone(), row.pid)
                .await
            {
                Ok(current) => row = current,
                Err(error) => {
                    tracing::warn!(vm = %row.id, %error, "failed to persist interrupted start state");
                    row.state = "starting".into();
                }
            }
        }
        tracing::info!(vm = %row.id, pid = row.pid, "stopping interrupted start");
        if let Err(error) = self.stop_process(&row).await {
            let pid = row.pid;
            tracing::warn!(vm = %row.id, error = %format_args!("{error:#}"), "interrupted start could not be stopped");
            let message = format!("interrupted start could not be stopped: {error:#}");
            return self.set_state(row, "starting", Some(message), pid).await;
        }
        self.record_stopped(row).await
    }

    /// Finalizes a dead VM: `starting` becomes `failed` (the start never completed), every
    /// other state `stopped`.
    pub(crate) async fn record_stopped(
        &self,
        row: firemage_orm::vms::Model,
    ) -> anyhow::Result<firemage_orm::vms::Model> {
        self.services_vm_stopped(&row.id).await;
        self.vmm_tolerance.forget(&row.id);
        self.clear_update_journal(&row.id)?;
        self.mounts_detach(&row.id).await;
        let interrupted = row.state == "starting";
        if interrupted {
            tracing::warn!(vm = %row.id, "vmm exited during start");
        } else if row.state != "stopped" {
            tracing::info!(vm = %row.id, from = %row.state, "vmm exited");
        }
        let mut is_clean = true;
        let mut error = if row.state == "stopped" {
            row.error.clone()
        } else if interrupted {
            Some("start did not complete: the VMM process is gone".into())
        } else {
            None
        };
        {
            self.ensure_stopped_process(&row).await?;
            self.clear_shutdown(&row)?;
            self.unregister_egress(&row.id).await;
            let spec: VmSpec = serde_json::from_str(&row.spec)?;
            if spec.network.is_some()
                && let Err(cleanup) = self.netmon().teardown_network(&row.id).await
            {
                error = Some(format!("network cleanup incomplete: {cleanup:#}"));
                is_clean = false;
            }
            // A guest that exited on its own still owns its cgroup; release it like Stop does.
            if let Err(cleanup) = self.cleanup_cgroup(&row).await {
                error = Some(format!("cgroup cleanup failed: {cleanup:#}"));
                is_clean = false;
            }
        }
        if !is_clean {
            tracing::warn!(vm = %row.id, error = error.as_deref(), "vm cleanup after exit incomplete");
        }
        let state = if interrupted { "failed" } else { "stopped" };
        let changed = row.state != state;
        let row = self.set_state(row, state, error, None).await?;
        self.clear_start_pending(&row.id)?;
        if changed {
            let _ = self.services_vm_started(&row).await;
        } else if is_clean {
            // A clean repeat over an already stopped row: the next pass would change nothing.
            self.settled_stops.settle(&row);
        }
        Ok(row)
    }
}
