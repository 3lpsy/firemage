use crate::Runtime;
use anyhow::Context;
use firemage_errors::ExpectedContext;
use firemage_guest_control_protocol::{Command, Status};
use firemage_mount_types::MountRunPhase;
use firemage_orm::vms;
use firemage_wire::VmSpec;

impl Runtime {
    pub(super) async fn mounts_suspend_owned(
        &self,
        row: &vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<Status> {
        let run = self.guest_mount_run_identity(row)?.expected(
            firemage_errors::Kind::Conflict,
            "compatible mount run is unavailable",
        )?;
        let owner = self
            .guest_mount_freeze_owner(row)?
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let status = self.guest_control_status(row, spec).await?;
        self.record_guest_mount_phase(row, MountRunPhase::Suspended, Some(owner.clone()))?;
        self.mount_run_exchange(
            row,
            spec,
            status.generation,
            Command::SuspendRun {
                run_token: run.run_token,
                freeze_id: owner,
            },
        )
        .await?;
        Ok(status)
    }

    pub(super) async fn mounts_suspend_final(
        &self,
        row: &vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        let run = self.guest_mount_run_identity(row)?.expected(
            firemage_errors::Kind::Conflict,
            "compatible mount run is unavailable",
        )?;
        if self.guest_mount_freeze_owner(row)?.is_none()
            && let Ok(progress) = self.guest_mount_progress(row, spec).await
            && progress.run_token.as_deref() == Some(run.run_token.as_str())
            && progress.phase == MountRunPhase::Suspended
        {
            self.record_guest_mount_phase(row, MountRunPhase::Suspended, Some(run.run_token))?;
        }
        self.mounts_suspend_owned(row, spec).await?;
        Ok(())
    }

    pub(super) async fn mounts_resume_owned(
        &self,
        row: &vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<Status> {
        let run = self.guest_mount_run_identity(row)?.expected(
            firemage_errors::Kind::Conflict,
            "compatible mount run is unavailable",
        )?;
        let owner = self
            .guest_mount_freeze_owner(row)?
            .context("mount suspension has no owner")?;
        let status = self.guest_control_status(row, spec).await?;
        self.mount_run_exchange(
            row,
            spec,
            status.generation,
            Command::ResumeRun {
                run_token: run.run_token,
                freeze_id: owner,
            },
        )
        .await?;
        self.record_guest_mount_phase(row, MountRunPhase::Active, None)?;
        Ok(status)
    }

    /// Failed pause/update cleanup cannot reach abort until independent writer fencing succeeded.
    pub(crate) async fn mounts_abort_owned(
        &self,
        row: &vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        let before = self.guest_mount_run_identity(row)?.expected(
            firemage_errors::Kind::Conflict,
            "compatible mount run is unavailable",
        )?;
        let owner = self
            .guest_mount_freeze_owner(row)?
            .context("mount suspension has no owner")?;
        self.stop_mount_supervisor(&row.id).await?;
        anyhow::ensure!(
            self.guest_mount_run_identity(row)?.as_ref() == Some(&before),
            "mount run changed while fencing cleanup"
        );
        let status = self.guest_control_status(row, spec).await?;
        // The saved intent can precede delivery. Acquire the same owner before aborting it.
        self.mount_run_exchange(
            row,
            spec,
            status.generation,
            Command::SuspendRun {
                run_token: before.run_token.clone(),
                freeze_id: owner.clone(),
            },
        )
        .await?;
        self.mount_run_exchange(
            row,
            spec,
            status.generation,
            Command::AbortSuspension {
                run_token: before.run_token,
                freeze_id: owner,
                bindings: status
                    .mounts
                    .iter()
                    .map(firemage_guest_control_protocol::MountRunBinding::from)
                    .collect(),
            },
        )
        .await?;
        self.record_guest_mount_phase(row, MountRunPhase::Active, None)
    }
}
