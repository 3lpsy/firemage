use super::state::Work;
use crate::Runtime;
use firemage_guest_control_protocol::Command;
use firemage_mount_types::{MountErrorCode, MountRunPhase};
use std::time::Duration;

impl Runtime {
    // Deferred admission checks the current grant, catalog, process and exact guest generation.
    pub(super) async fn validate_mount_work(
        &self,
        work: &Work,
        deadline: tokio::time::Instant,
    ) -> anyhow::Result<()> {
        let (runtime, work, handle) = (
            self.clone(),
            work.clone(),
            tokio::runtime::Handle::current(),
        );
        self.mount_metadata_read(work.cancelled.clone(), deadline, move || {
            handle.block_on(runtime.validate_mount_work_inner(&work))
        })
        .await
    }

    async fn validate_mount_work_inner(&self, work: &Work) -> anyhow::Result<()> {
        self.ensure_mount_catalog_ready(work.id())?;
        if !work.allow_stopping {
            self.ensure_live_update_active(&work.row.id)?;
        }
        let row = firemage_queries::vm(&self.db, &work.row.owner_id, &work.row.id).await?;
        anyhow::ensure!(
            row.pid == work.row.pid && row.process_start == work.row.process_start,
            "mount guest process changed"
        );
        let run = self
            .guest_mount_run_identity(&row)?
            .ok_or_else(|| anyhow::anyhow!("mount run disappeared"))?;
        anyhow::ensure!(
            run.run_token == work.run.run_token && run.current_bindings.contains(&work.binding),
            "mount binding changed before admission"
        );
        anyhow::ensure!(
            work.blocking || run.phase == MountRunPhase::Active,
            "background mount run is suspended"
        );
        let spec: firemage_wire::VmSpec = serde_json::from_str(&row.spec)?;
        let attachment = &work.binding.config.attachment;
        anyhow::ensure!(
            spec.mounts
                .iter()
                .any(|current| current.is_data_binding_equal(attachment)),
            "mount attachment was removed"
        );
        let current = self
            .guest_attachment_config(&row.owner_id, attachment)
            .await?;
        anyhow::ensure!(
            current
                .attachment
                .is_data_binding_equal(&work.binding.config.attachment)
                && current.limits == work.binding.config.limits
                && current.filter() == work.binding.config.filter(),
            "mount catalog definition changed"
        );
        let mut selected = spec;
        selected.mounts = vec![attachment.clone()];
        self.validate_mount_dependencies(&row.owner_id, &selected)
            .await
    }

    pub(super) async fn publish_mount_failure(&self, work: &Work, code: MountErrorCode) {
        if work.cancelled.is_cancelled() {
            return;
        }
        let publish = async {
            let (runtime, row) = (self.clone(), work.row.clone());
            let run = self
                .mount_metadata_read(
                    work.cancelled.clone(),
                    tokio::time::Instant::now() + Duration::from_secs(2),
                    move || runtime.guest_mount_run_identity(&row),
                )
                .await?;
            anyhow::ensure!(
                run.as_ref()
                    .is_some_and(|run| run.run_token == work.run.run_token
                        && run.current_bindings.contains(&work.binding)),
                "stale mount failure"
            );
            let generation = self
                .guest_control_status(&work.row, &work.spec)
                .await?
                .generation;
            self.mount_run_exchange(
                &work.row,
                &work.spec,
                generation,
                Command::MountFailure {
                    run_token: work.run.run_token.clone(),
                    mount_id: work.id().into(),
                    binding_generation: work.binding.generation,
                    code,
                },
            )
            .await?;
            anyhow::Ok(())
        };
        let _ = tokio::time::timeout(Duration::from_secs(2), publish).await;
    }
}
