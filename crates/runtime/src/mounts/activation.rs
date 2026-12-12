use crate::Runtime;
use crate::state_lock::StateLock;
use firemage_mount_storage::SourceUnavailable;
use firemage_mount_types::{MountDefinition, MountSource};
use firemage_mount_worker::WorkerClient;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

impl Runtime {
    /// Cancellation fences admitted descriptor work before this setup task is joined.
    pub(crate) async fn ensure_mount_source_connected_cancelled(
        &self,
        owner: &str,
        id: &str,
        cancelled: CancellationToken,
        deadline: tokio::time::Instant,
    ) -> anyhow::Result<()> {
        let lock_id = format!("mount-config:{id}");
        let _configuration = tokio::select! {
            _ = cancelled.cancelled() => anyhow::bail!("mount source setup cancelled"),
            result = tokio::time::timeout_at(deadline, self.lock(&lock_id)) => result?,
        };
        self.ensure_mount_access_current(owner, id)?;
        let row = firemage_queries::mount_for_use(&self.db, owner, id, false).await?;
        let definition: MountDefinition = serde_json::from_str(&row.spec)?;
        definition.ensure_valid().map_err(anyhow::Error::msg)?;
        let client = self.mount_worker_client(id).await?;
        let status = status(client.clone()).await?;
        if status.source_connected && !status.source_failed {
            return Ok(());
        }
        match definition.source {
            MountSource::Remote { .. } => return Err(SourceUnavailable.into()),
            MountSource::Local { .. } => return Err(SourceUnavailable.into()),
            MountSource::S3 { .. } => {}
        }
        let epoch = status
            .source_epoch
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("mount source epoch exhausted"))?;
        let mut admitted = None;
        let setup = async {
            let (stream, binding, epoch) = self
                .mount_source_stream(&row.owner_id, id, &definition, Some(epoch))
                .await?;
            anyhow::ensure!(!cancelled.is_cancelled(), "mount source setup cancelled");
            // Sending descriptors is short; cancellation owns the key before waiting on the actor.
            let command =
                admitted.insert(client.admit_source(stream, binding, epoch, None, false)?);
            wait_command(client.clone(), command).await
        };
        let result = tokio::select! {
            _ = cancelled.cancelled() => Err(anyhow::anyhow!("mount source setup cancelled")),
            result = tokio::time::timeout_at(deadline, setup) => match result {
                Ok(result) => result,
                Err(_) => Err(SourceUnavailable.into()),
            },
        };
        if result.is_err() {
            if let Some(key) = admitted {
                self.cancel_source_admission(id, client, &key).await?;
            }
            self.stop_mount_storage_broker(id).await?;
        }
        result
    }

    async fn cancel_source_admission(
        &self,
        id: &str,
        client: WorkerClient,
        key: &str,
    ) -> anyhow::Result<()> {
        let key_owned = key.to_owned();
        let pending = client.clone();
        let cancelled =
            crate::spawn_blocking_operation(move || pending.cancel_command(&key_owned)).await?;
        let completion = if cancelled.is_ok() {
            tokio::time::timeout(
                Duration::from_secs(2),
                command_completion(client.clone(), key),
            )
            .await
            .is_ok_and(|result| result.is_ok())
        } else {
            false
        };
        if !completion {
            let control = self
                .mount_worker_cancellations
                .lock_checked("mount worker cancellations")?
                .get(id)
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("mount writer fence is unavailable"))?;
            control.cancellation.terminate()?;
            let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
            while !control.cancellation.is_exited()? {
                anyhow::ensure!(
                    tokio::time::Instant::now() < deadline,
                    "mount source writer exit could not be confirmed"
                );
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
        Ok(())
    }
}

async fn status(client: WorkerClient) -> anyhow::Result<firemage_mount_worker::WorkerStatus> {
    crate::spawn_blocking_operation(move || client.status())
        .await?
        .map_err(Into::into)
}
async fn wait_command(client: WorkerClient, key: &str) -> anyhow::Result<()> {
    match command_completion(client, key).await? {
        firemage_mount_worker::CommandResult::Done => Ok(()),
        firemage_mount_worker::CommandResult::Deferred { reason } => {
            Err(std::io::Error::other(firemage_mount_worker::AdmissionDeferred { reason }).into())
        }
        firemage_mount_worker::CommandResult::Failed { failure } => Err(failure.into()),
    }
}
async fn command_completion(
    client: WorkerClient,
    key: &str,
) -> anyhow::Result<firemage_mount_worker::CommandResult> {
    loop {
        let (poll, key) = (client.clone(), key.to_owned());
        if let Some(result) =
            crate::spawn_blocking_operation(move || poll.poll_command(&key)).await??
        {
            return Ok(result);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
