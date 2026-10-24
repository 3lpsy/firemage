use crate::Runtime;
use firemage_guest_control_protocol::Binding;
use firemage_mount_worker::CommandResult;
use std::time::Duration;
use tokio::time::Instant;

impl Runtime {
    pub(super) async fn renew_mount_comparisons(
        &self,
        row: &firemage_orm::vms::Model,
        binding: &Binding,
    ) -> anyhow::Result<()> {
        let mount = &binding.config.attachment.mount_id;
        let generation = binding.generation;
        let previous = generation
            .checked_sub(1)
            .ok_or_else(|| anyhow::anyhow!("invalid retry generation"))?;
        let cancelled = self.live_update_token(&row.id);
        let deadline = Instant::now() + Duration::from_secs(90);
        let client = self
            .ensure_mount_worker_client_cancelled(
                &row.owner_id,
                mount,
                binding.config.attachment.direction != firemage_mount_types::Direction::HostToVm,
                cancelled.clone(),
                deadline,
            )
            .await?;
        self.ensure_live_update_active(&row.id)?;
        let (renew, vm) = (client.clone(), row.id.clone());
        let key = crate::spawn_blocking_operation(move || {
            renew.admit_renew_generation(&vm, previous, generation)
        })
        .await??;
        let wait = async {
            loop {
                let (poll, key) = (client.clone(), key.clone());
                match crate::spawn_blocking_operation(move || poll.poll_command(&key)).await?? {
                    Some(CommandResult::Done) => return anyhow::Ok(()),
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
            _ = cancelled.cancelled() => Err(anyhow::anyhow!("mount retry cancelled")),
            result = tokio::time::timeout_at(deadline, wait) => result.map_err(anyhow::Error::from).and_then(|result| result),
        };
        if result.is_err() {
            let cancel = client.clone();
            let _ = crate::spawn_blocking_operation(move || cancel.cancel_command(&key)).await;
            self.fence_mount_transfers(&row.id, Some(mount)).await?;
        }
        result?;
        self.ensure_live_update_active(&row.id)
    }
}
