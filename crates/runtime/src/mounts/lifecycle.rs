use crate::Runtime;
use firemage_mount_types::Direction;
use firemage_wire::VmSpec;
use std::time::Duration;
use tracing::Instrument;

impl Runtime {
    // Boot admission validates static policy; remote transport belongs to the attachment controller.
    pub(crate) async fn mounts_preflight(
        &self,
        owner: &str,
        id: &str,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        self.ensure_mount_init(id, spec)?;
        self.validate_mount_dependencies(owner, spec).await
    }

    pub(crate) async fn mounts_pause(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        if spec.mounts.is_empty() && self.guest_mount_run_identity(row)?.is_none() {
            return Ok(());
        }
        super::logged::logged(&row.id, "pause", self.mounts_freeze_for_pause(row, spec)).await
    }

    async fn mounts_freeze_for_pause(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(48);
        let frozen = tokio::time::timeout_at(deadline, async {
            self.stop_mount_supervisor(&row.id).await?;
            self.mounts_suspend_owned(row, spec).await?;
            let run = self
                .guest_mount_run_identity(row)?
                .ok_or_else(|| anyhow::anyhow!("mount run disappeared"))?;
            let supervisor = self.ensure_mount_supervisor(row, spec, &run, false).await?;
            let requests = self
                .enqueue_mount_bindings(
                    &supervisor,
                    row,
                    spec,
                    &run.current_bindings,
                    super::supervisor::PassOptions {
                        deadline: Some(deadline),
                        ..Default::default()
                    },
                )
                .await?;
            self.await_mount_bindings(&supervisor, &requests, deadline)
                .await?;
            self.record_mounts_frozen(&row.id, spec)?;
            self.stop_mount_supervisor(&row.id).await
        })
        .await
        .map_err(anyhow::Error::from)
        .and_then(|result| result);
        if frozen.is_err() {
            self.stop_mount_supervisor(&row.id).await?;
            if self.guest_mount_freeze_owner(row)?.is_some() {
                let cleanup = tokio::time::timeout(
                    Duration::from_secs(5),
                    self.mounts_abort_owned(row, spec),
                )
                .await;
                if !matches!(cleanup, Ok(Ok(()))) {
                    tracing::warn!(vm=%row.id,"failed pause remains suspended; cleanup did not complete");
                }
            }
        }
        frozen
    }

    /// Every outbound binding is attempted or named unfinished under one VM-wide final budget.
    pub(crate) async fn mounts_final_sync(&self, row: &firemage_orm::vms::Model, spec: &VmSpec) {
        if spec.mounts.is_empty() {
            return;
        }
        self.mounts_final_pass(row, spec)
            .instrument(firemage_vm_log_layer::vm_span!(
                row.id,
                Mount,
                phase = "final sync"
            ))
            .await;
    }

    async fn mounts_final_pass(&self, row: &firemage_orm::vms::Model, spec: &VmSpec) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(40);
        let final_pass = tokio::time::timeout_at(deadline, async {
            self.stop_mount_supervisor(&row.id).await?;
            self.mounts_suspend_final(row, spec).await?;
            let run = self
                .guest_mount_run_identity(row)?
                .ok_or_else(|| anyhow::anyhow!("mount run disappeared"))?;
            let outbound = run
                .current_bindings
                .iter()
                .filter(|binding| binding.config.attachment.direction != Direction::HostToVm)
                .cloned()
                .collect::<Vec<_>>();
            let supervisor = self.ensure_mount_supervisor(row, spec, &run, true).await?;
            let requests = self
                .enqueue_mount_bindings(
                    &supervisor,
                    row,
                    spec,
                    &outbound,
                    super::supervisor::PassOptions {
                        deadline: Some(deadline),
                        allow_stopping: true,
                        ..Default::default()
                    },
                )
                .await?;
            self.await_mount_bindings(&supervisor, &requests, deadline)
                .await
        })
        .await;
        if matches!(final_pass, Ok(Ok(()))) {
            tracing::info!("final mount sync finished");
        } else {
            for attachment in spec
                .mounts
                .iter()
                .filter(|attachment| attachment.direction != Direction::HostToVm)
            {
                tracing::warn!(vm=%row.id,mount=%attachment.mount_id,"final mount reconciliation did not complete before stop");
            }
        }
        if let Err(error) = self.stop_mount_supervisor(&row.id).await {
            tracing::warn!(vm=%row.id,error=%format_args!("{error:#}"),"final mount writer cleanup failed");
        }
    }

    pub(crate) async fn mounts_detach(&self, id: &str) {
        if let Err(error) = self.stop_mount_supervisor(id).await {
            tracing::warn!(vm=id,%error,"mount supervisor cleanup failed");
        }
        let mounts = self
            .mount_streams
            .lock()
            .await
            .remove(id)
            .unwrap_or_default();
        if !mounts.is_empty() {
            tracing::debug!(
                vm = id,
                log_source = "mount",
                streams = mounts.len(),
                "mount streams detached"
            );
        }
        for mount in mounts {
            self.untrack_mount_stream(id, &mount);
        }
    }
}
