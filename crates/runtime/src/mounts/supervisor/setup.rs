use super::state::{Inflight, Work};
use crate::Runtime;
use firemage_mount_types::{Direction, SyncOperation};
use firemage_mount_worker::{CommandResult, WorkerClient};
use std::time::Duration;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

impl Runtime {
    pub(super) async fn admit_mount_work(
        &self,
        work: &mut Work,
        cancelled: CancellationToken,
    ) -> anyhow::Result<Inflight> {
        let deadline = work
            .deadline
            .unwrap_or_else(|| Instant::now() + Duration::from_secs(90))
            .min(Instant::now() + Duration::from_secs(90));
        let _slot = tokio::select! {
            _ = cancelled.cancelled() => anyhow::bail!("mount admission cancelled"),
            permit = tokio::time::timeout_at(deadline, self.mount_setup_slots.acquire()) => permit??,
        };
        self.validate_mount_work(work, deadline).await?;
        anyhow::ensure!(!cancelled.is_cancelled(), "mount admission cancelled");
        let attachment = &work.binding.config.attachment;
        let client = self
            .ensure_mount_worker_client_cancelled(
                &work.row.owner_id,
                work.id(),
                attachment.direction != Direction::HostToVm,
                cancelled.clone(),
                deadline,
            )
            .await?;
        self.ensure_mount_source_connected_cancelled(
            &work.row.owner_id,
            work.id(),
            cancelled.clone(),
            deadline,
        )
        .await?;
        self.validate_mount_work(work, deadline).await?;
        let connected = self
            .mount_streams
            .lock()
            .await
            .get(&work.row.id)
            .is_some_and(|ids| ids.iter().any(|id| id == work.id()));
        if !connected {
            if work.reset_baseline {
                let (reset, id) = (client.clone(), work.row.id.clone());
                let key =
                    crate::spawn_blocking_operation(move || reset.admit_forget(&id)).await??;
                let waiting = work.clone();
                consume_reset(
                    work,
                    self.wait_mount_setup_command(
                        &waiting,
                        client.clone(),
                        key,
                        cancelled.clone(),
                        deadline,
                    ),
                )
                .await?;
            }
            self.attach_mount_work(work, client.clone(), cancelled.clone(), deadline)
                .await?;
        }
        let start = async {
            self.validate_mount_work(work, deadline).await?;
            anyhow::ensure!(
                !cancelled.is_cancelled()
                    && work
                        .deadline
                        .is_none_or(|deadline| Instant::now() < deadline),
                "mount admission expired"
            );
            let operation = SyncOperation {
                run_token: work.run.run_token.clone(),
                binding_generation: work.binding.generation,
                operation_id: uuid::Uuid::new_v4().to_string(),
            };
            let (start, id, restore, blocking, timeout) = (
                client.clone(),
                work.row.id.clone(),
                work.restore,
                work.blocking,
                work.timeout(),
            );
            let key = crate::spawn_blocking_operation(move || {
                start.start_sync(&id, restore, operation, blocking, timeout)
            })
            .await??;
            anyhow::Ok(key)
        }
        .await;
        match start {
            Ok(operation) => Ok(Inflight { client, operation }),
            Err(error) => {
                if !error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(firemage_mount_worker::is_admission_deferred)
                {
                    self.fence_mount_transfers(&work.row.id, Some(work.id()))
                        .await?;
                }
                Err(error)
            }
        }
    }

    async fn attach_mount_work(
        &self,
        work: &Work,
        client: WorkerClient,
        cancelled: CancellationToken,
        deadline: Instant,
    ) -> anyhow::Result<()> {
        let stream = tokio::select! {
            _ = cancelled.cancelled() => anyhow::bail!("mount attach cancelled"),
            stream = tokio::time::timeout_at(deadline, self.connect_guest(&work.row, &work.spec, self.guest_mount_port(&work.row))) => stream??,
        }.into_std()?;
        stream.set_nonblocking(false)?;
        self.validate_mount_work(work, deadline).await?;
        anyhow::ensure!(!cancelled.is_cancelled(), "mount attach cancelled");
        self.track_cancelled_mount_stream(&work.row.id, work.id(), &stream, &cancelled)?;
        let epoch = u64::from_le_bytes(uuid::Uuid::new_v4().as_bytes()[..8].try_into()?).max(1);
        let (attach, id, binding, direction, generation, blocking) = (
            client.clone(),
            work.row.id.clone(),
            work.id().to_owned(),
            work.binding.config.attachment.direction,
            work.binding.generation,
            work.blocking,
        );
        // Own the admission key before waiting; neither timeout nor cancellation is writer completion.
        let key = crate::spawn_blocking_operation(move || {
            attach.admit_attach_generation(
                id, binding, epoch, stream, direction, generation, blocking,
            )
        })
        .await??;
        self.wait_mount_setup_command(work, client, key, cancelled.clone(), deadline)
            .await?;
        anyhow::ensure!(
            !cancelled.is_cancelled(),
            "mount attachment admission cancelled"
        );
        let mut streams = self.mount_streams.lock().await;
        let ids = streams.entry(work.row.id.clone()).or_default();
        if !ids.iter().any(|id| id == work.id()) {
            ids.push(work.id().into());
        }
        Ok(())
    }

    async fn wait_mount_setup_command(
        &self,
        work: &Work,
        client: WorkerClient,
        key: String,
        cancelled: CancellationToken,
        deadline: Instant,
    ) -> anyhow::Result<()> {
        let wait = async {
            loop {
                let (poll, key) = (client.clone(), key.clone());
                match crate::spawn_blocking_operation(move || poll.poll_command(&key)).await?? {
                    Some(CommandResult::Done) => return Ok(()),
                    Some(CommandResult::Failed { failure }) => return Err(failure.into()),
                    Some(CommandResult::Deferred { reason }) => {
                        return Err(std::io::Error::other(
                            firemage_mount_worker::AdmissionDeferred { reason },
                        )
                        .into());
                    }
                    None => tokio::time::sleep(Duration::from_millis(100)).await,
                }
            }
        };
        let result = tokio::select! {
            _ = cancelled.cancelled() => Err(anyhow::anyhow!("mount attach cancelled")),
            result = tokio::time::timeout_at(deadline, wait) => result.map_err(anyhow::Error::from).and_then(|result| result),
        };
        if result.is_err() {
            let (cancel, key) = (client, key);
            let _ = crate::spawn_blocking_operation(move || cancel.cancel_command(&key)).await;
            self.fence_mount_transfers(&work.row.id, Some(work.id()))
                .await?;
            return result;
        }
        result
    }
}

// A disk-reset receipt survives failed attachment and sync admission for this binding.
pub(super) async fn consume_reset(
    work: &mut Work,
    acknowledgement: impl std::future::Future<Output = anyhow::Result<()>>,
) -> anyhow::Result<()> {
    acknowledgement.await?;
    work.reset_baseline = false;
    Ok(())
}
