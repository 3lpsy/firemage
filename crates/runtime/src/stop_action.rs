use crate::Runtime;
use firemage_orm::vms;
use firemage_wire::{Vm, VmSpec, VmStopPhase};

impl Runtime {
    pub(crate) async fn stop_action(&self, owner: &str, id: &str) -> anyhow::Result<Vm> {
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        anyhow::ensure!(
            spec.socket.is_none()
                || row.pid.is_some()
                || self.children.lock().await.contains_key(id),
            "attached VM process cannot be force-stopped; use shutdown"
        );
        let (mut admission, cancelled_update) = self.begin_stop(id);
        if !admission.is_leader() {
            return admission.wait().await;
        }
        let result = async {
            if cancelled_update && let Err(error) = self.fence_mount_transfers(id, None).await {
                tracing::warn!(vm=id, %error, "preempted mount cleanup incomplete; stopping will retry fencing");
            }
            let _guard = self.lock(id).await;
            let row = firemage_queries::vm(&self.db, owner, id).await?;
            let sync = row.state == "running" && !cancelled_update;
            let pid = row.pid;
            let row = self.set_state(row, "stopping", None, pid).await?;
            crate::view(self.finish_stop(row, sync).await?)
        }
        .await;
        admission.complete(&result);
        result
    }

    /// Check the run under the VM lock before publishing any stop or update cancellation.
    pub(crate) async fn stop_run_action(
        &self,
        owner: &str,
        id: &str,
        run_id: &str,
    ) -> anyhow::Result<Vm> {
        let guard = self.lock(id).await;
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        firemage_queries::run(&self.db, owner, id, run_id).await?;
        let active = firemage_queries::active_run(&self.db, owner, id).await?;
        if !active.is_some_and(|run| run.id == run_id) {
            return self.view_current(row);
        }
        let (mut admission, cancelled_update) = self.begin_stop(id);
        if !admission.is_leader() {
            drop(guard);
            return admission.wait().await;
        }
        let result = async {
            if cancelled_update && let Err(error) = self.fence_mount_transfers(id, None).await {
                tracing::warn!(vm=id, %error, "preempted mount cleanup incomplete; stopping will retry fencing");
            }
            let sync = row.state == "running" && !cancelled_update;
            let pid = row.pid;
            let row = self.set_state(row, "stopping", None, pid).await?;
            crate::view(self.finish_stop(row, sync).await?)
        }.await;
        admission.complete(&result);
        result
    }

    // Persisted stopping intent resumes after server restart without waiting for another full sync.
    pub(crate) async fn recover_stopping(&self, row: vms::Model) -> anyhow::Result<vms::Model> {
        let (admission, _) = self.begin_stop(&row.id);
        if !admission.is_leader() {
            // A queued Stop owns this intent and needs the VM lock held by this refresh.
            return Ok(row);
        }
        let result = self.finish_stop(row, false).await;
        admission.complete(
            &result
                .as_ref()
                .map_err(|error| anyhow::anyhow!("{error:#}"))
                .and_then(|row| crate::view(row.clone())),
        );
        result
    }

    async fn finish_stop(&self, row: vms::Model, sync: bool) -> anyhow::Result<vms::Model> {
        let result = self.finish_stop_inner(&row, sync).await;
        match result {
            Ok(()) => self.set_state(row, "stopped", None, None).await,
            Err(error) => {
                let pid = row.pid;
                tracing::warn!(vm=%row.id, error=%format_args!("{error:#}"), "VM stop incomplete");
                self.set_state(
                    row,
                    "stopping",
                    Some(format!("Stop incomplete: {error:#}")),
                    pid,
                )
                .await?;
                Err(error)
            }
        }
    }

    async fn finish_stop_inner(&self, row: &vms::Model, sync: bool) -> anyhow::Result<()> {
        let id = &row.id;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        self.services_vm_stopped(id).await;
        if sync {
            self.set_stop_phase(id, VmStopPhase::SyncingMounts);
            self.mounts_final_sync(row, &spec).await;
        }
        self.set_stop_phase(id, VmStopPhase::StoppingProcess);
        self.stop_process(row).await?;
        self.ensure_stopped_process(row).await?;
        self.set_stop_phase(id, VmStopPhase::CleaningUp);
        self.rotate_serial_log(row).await;
        self.unregister_egress(id).await;
        if spec.network.is_some() {
            self.teardown_network(id).await?;
        }
        self.cleanup_cgroup(row).await?;
        self.clear_update_journal(id)?;
        self.clear_shutdown(row)?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "tests/stop_tests.rs"]
mod tests;
