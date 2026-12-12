use super::manager::call;
use crate::Runtime;
use crate::state_lock::StateLock;

impl Runtime {
    /// Refuses while any VM references the mount; the caller holds `mount-config:{id}`.
    pub(crate) async fn stop_mount_worker(&self, owner: &str, id: &str) -> anyhow::Result<()> {
        firemage_queries::mount_owned(&self.db, owner, id).await?;
        firemage_errors::ensure_state!(
            firemage_queries::mount_references(&self.db, id)
                .await?
                .is_empty(),
            "detach VMs before stopping a mount worker"
        );
        self.shutdown_mount_worker(id).await
    }

    /// Stops the worker and its storage broker; the caller holds `mount-config:{id}`.
    pub(crate) async fn shutdown_mount_worker(&self, id: &str) -> anyhow::Result<()> {
        if let Some(worker) = self.mount_workers.lock().await.remove(id) {
            call(worker, |handle| handle.shutdown()).await?;
        }
        self.mount_worker_cancellations
            .lock_checked("mount worker cancellations")?
            .remove(id);
        self.stop_mount_storage_broker(id).await
    }

    /// Called under the mount configuration lock after its row and worker are gone.
    pub(crate) async fn delete_mount_private_state(&self, id: &str) -> anyhow::Result<()> {
        firemage_wire::ensure_asset_id(id)?;
        self.finish_ignore_transitions(id)?;
        self.delete_mount_diagnostics(id).await?;
        let root = self.config.data_dir().join("mount-state");
        let directory = root.join(id);
        crate::spawn_blocking_operation(move || {
            match std::fs::symlink_metadata(&directory) {
                Ok(metadata) => {
                    anyhow::ensure!(
                        metadata.is_dir() && !metadata.file_type().is_symlink(),
                        "mount private state is not a directory"
                    );
                    anyhow::ensure!(
                        std::fs::canonicalize(&root)? == root,
                        "mount state parent was replaced"
                    );
                    std::fs::remove_dir_all(directory)?;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
            anyhow::Ok(())
        })
        .await?
    }
}
