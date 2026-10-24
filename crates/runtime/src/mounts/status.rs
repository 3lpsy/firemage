use super::manager::call_client;
use crate::Runtime;
use firemage_mount_worker::WorkerStatus;

impl Runtime {
    /// Shared source access does not grant access to another VM's guest diagnostics.
    pub async fn mount_worker_status(
        &self,
        owner: &str,
        id: &str,
    ) -> anyhow::Result<Option<WorkerStatus>> {
        self.ensure_mount_access_current(owner, id)?;
        firemage_queries::mount_for_use(&self.db, owner, id, false).await?;
        let worker = self.mount_workers.lock().await.get(id).cloned();
        let Some(worker) = worker else {
            return Ok(None);
        };
        let status = call_client(worker, |client| client.status()).await?;
        Ok(Some(
            self.visible_mount_worker_status(owner, id, status).await?,
        ))
    }

    async fn visible_mount_worker_status(
        &self,
        owner: &str,
        mount: &str,
        mut status: WorkerStatus,
    ) -> anyhow::Result<WorkerStatus> {
        let visible = firemage_queries::mount_owned_attachment_ids(&self.db, owner, mount).await?;
        self.ensure_mount_access_current(owner, mount)?;
        firemage_queries::mount_for_use(&self.db, owner, mount, false).await?;
        status.diagnostics.retain(|vm, _| visible.contains(vm));
        for snapshot in status.diagnostics.values_mut() {
            crate::mount_diagnostics::clear_resolution_metadata(snapshot);
        }
        status
            .attachment_states
            .retain(|vm, _| visible.contains(vm));
        status
            .attachment_errors
            .retain(|vm, _| visible.contains(vm));
        status.failed_attachments.retain(|vm| visible.contains(vm));
        status.attachments = status.attachment_states.len();
        if !status
            .active_attachment
            .as_ref()
            .is_some_and(|vm| visible.contains(vm))
        {
            status.active_attachment = None;
            status.activity = None;
        }
        // The worker's aggregate error may come from any guest; use only an owned attachment.
        status.error = status.attachment_errors.values().next().cloned();
        Ok(status)
    }
}

#[cfg(test)]
#[path = "tests/status_tests.rs"]
mod tests;
