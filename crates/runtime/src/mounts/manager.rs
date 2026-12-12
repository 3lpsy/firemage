use crate::Runtime;
use crate::state_lock::StateLock;
use firemage_errors::ExpectedContext;
use firemage_mount_types::{MountDefinition, MountSource};
use firemage_mount_worker::{WorkerClient, WorkerHandle};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

pub(crate) type Worker = Arc<Mutex<WorkerHandle>>;
pub(crate) type Workers = Arc<tokio::sync::Mutex<HashMap<String, Worker>>>;

pub(crate) async fn call<T: Send + 'static>(
    worker: Worker,
    operation: impl FnOnce(&mut WorkerHandle) -> std::io::Result<T> + Send + 'static,
) -> anyhow::Result<T> {
    crate::spawn_blocking_operation(move || {
        let mut handle = worker
            .lock()
            .map_err(|_| std::io::Error::other("mount worker lock failed"))?;
        operation(&mut handle)
    })
    .await?
    .map_err(Into::into)
}

pub(crate) async fn call_client<T: Send + 'static>(
    worker: Worker,
    operation: impl FnOnce(firemage_mount_worker::WorkerClient) -> std::io::Result<T> + Send + 'static,
) -> anyhow::Result<T> {
    let client = call(worker, |handle| handle.client()).await?;
    crate::spawn_blocking_operation(move || operation(client))
        .await?
        .map_err(Into::into)
}

impl Runtime {
    pub(crate) async fn mount_worker(&self, id: &str) -> anyhow::Result<Worker> {
        self.mount_workers.lock().await.get(id).cloned().expected(
            firemage_errors::Kind::Conflict,
            "mount worker is not running",
        )
    }

    pub(crate) async fn mount_worker_client(&self, id: &str) -> anyhow::Result<WorkerClient> {
        call(self.mount_worker(id).await?, |handle| handle.client()).await
    }
}

impl Runtime {
    /// `references` are the mount's attachments from before the grant changed.
    pub async fn revoke_mount_streams(
        &self,
        mount_id: &str,
        user: &str,
        references: Vec<firemage_orm::mount_attachments::Model>,
    ) -> anyhow::Result<()> {
        for attachment in references {
            self.cancel_mount_attachment(&attachment.vm_id, mount_id);
            self.fence_mount_transfers(&attachment.vm_id, Some(mount_id))
                .await?;
            let Ok(row) = firemage_queries::vm(&self.db, user, &attachment.vm_id).await else {
                continue;
            };
            let _guard = self.lock(&row.id).await;
            if let Ok(worker) = self.mount_worker(mount_id).await {
                let id = row.id.clone();
                call_client(worker, move |client| client.detach(&id)).await?;
            }
            if let Some(mounts) = self.mount_streams.lock().await.get_mut(&row.id) {
                mounts.retain(|id| id != mount_id);
            }
        }
        Ok(())
    }
}

impl Runtime {
    /// Caller holds the mount configuration lock; cleanup waits outside the registry.
    pub(super) async fn discard_dead_mount_worker(&self, id: &str) -> anyhow::Result<()> {
        let removed = self.mount_workers.lock().await.remove(id);
        self.mount_worker_cancellations
            .lock_checked("mount worker cancellations")?
            .remove(id);
        self.disconnect_mount_worker_streams(id).await;
        let stopped = match removed {
            Some(worker) => call(worker, |handle| handle.shutdown()).await,
            None => Ok(()),
        };
        let drained = self.stop_mount_storage_broker(id).await;
        stopped.and(drained)
    }

    pub(crate) async fn reap_idle_mount_worker(&self, id: &str) -> anyhow::Result<()> {
        let _configuration = self.lock(&format!("mount-config:{id}")).await;
        let existing = self.mount_workers.lock().await.get(id).cloned();
        let Some(worker) = existing else {
            return Ok(());
        };
        if !call(worker.clone(), |handle| handle.is_alive()).await? {
            drop(worker);
            return self.discard_dead_mount_worker(id).await;
        }
        let status = call_client(worker.clone(), |client| client.status()).await?;
        let row = firemage_queries::mounts_all(&self.db)
            .await?
            .into_iter()
            .find(|row| row.id == id);
        let is_remote = row
            .map(|row| serde_json::from_str::<MountDefinition>(&row.spec))
            .transpose()?
            .is_some_and(|definition| matches!(definition.source, MountSource::Remote { .. }));
        if status.attachments == 0
            && !(is_remote && status.source_connected)
            && Arc::strong_count(&worker) == 2
        {
            let removed = self.mount_workers.lock().await.remove(id);
            self.mount_worker_cancellations
                .lock_checked("mount worker cancellations")?
                .remove(id);
            crate::spawn_blocking_operation(move || {
                drop(removed);
                drop(worker);
            })
            .await?;
            self.stop_mount_storage_broker(id).await?;
        }
        Ok(())
    }
}
