use super::join::{joined, suspended, unavailable};
use crate::Runtime;
use firemage_mount_types::{MountErrorCode, MountRunPhase, MountStatusAvailability, VmMountStatus};
use firemage_wire::VmSpec;
use std::sync::LazyLock;

static READERS: LazyLock<tokio::sync::Semaphore> = LazyLock::new(|| tokio::sync::Semaphore::new(8));

impl Runtime {
    /// Read bounded guest progress, rechecking host authority without waiting for VM mutations.
    pub async fn vm_mount_status(&self, owner: &str, id: &str) -> anyhow::Result<VmMountStatus> {
        firemage_wire::ensure_asset_id(owner)?;
        firemage_wire::ensure_asset_id(id)?;
        let before = firemage_queries::vm(&self.db, owner, id).await?;
        let spec: VmSpec = serde_json::from_str(&before.spec)?;
        anyhow::ensure!(spec.mounts.len() <= 32, "too many mount attachments");
        firemage_mount_types::ensure_guest_destinations(&spec.mounts)
            .map_err(anyhow::Error::msg)?;
        for attachment in &spec.mounts {
            firemage_wire::ensure_asset_id(&attachment.mount_id)?;
        }
        if matches!(before.state.as_str(), "defined" | "stopped" | "failed") {
            return bounded(unavailable(
                &spec.mounts,
                MountStatusAvailability::Stopped,
                None,
            ));
        }
        let Ok(_reader) = READERS.try_acquire() else {
            return bounded(unavailable(
                &spec.mounts,
                MountStatusAvailability::Unavailable,
                Some(MountErrorCode::BindingUnavailable),
            ));
        };
        match tokio::time::timeout(
            std::time::Duration::from_secs(2),
            self.current_mount_status(owner, &before, &spec),
        )
        .await
        {
            Ok(result) => bounded(result?),
            Err(_) => bounded(unavailable(
                &spec.mounts,
                MountStatusAvailability::Unavailable,
                Some(MountErrorCode::BindingUnavailable),
            )),
        }
    }

    async fn mount_status_run_identity(
        &self,
        row: &firemage_orm::vms::Model,
    ) -> anyhow::Result<Option<crate::guest_control::MountRunIdentity>> {
        let runtime = self.clone();
        let row = row.clone();
        super::blocking::read(move || runtime.guest_mount_run_identity(&row)).await
    }

    async fn current_mount_status(
        &self,
        owner: &str,
        before: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<VmMountStatus> {
        let run = match self.mount_status_run_identity(before).await {
            Ok(Some(run)) => run,
            result => {
                return Ok(unavailable(
                    &spec.mounts,
                    MountStatusAvailability::Unavailable,
                    Some(if result.is_ok() {
                        MountErrorCode::RestartRequired
                    } else {
                        MountErrorCode::BindingUnavailable
                    }),
                ));
            }
        };
        let authority = self.mount_status_authority(owner, &spec.mounts).await;
        let guest = if before.state == "paused" {
            if run.phase == MountRunPhase::Suspended {
                Ok(suspended(&spec.mounts, &run))
            } else {
                Err(anyhow::anyhow!("paused mount run is not suspended"))
            }
        } else {
            self.guest_mount_progress(before, spec).await
        };
        let after_authority = self.mount_status_authority(owner, &spec.mounts).await;
        let after = firemage_queries::vm(&self.db, owner, &before.id).await?;
        let after_run = self.mount_status_run_identity(&after).await.ok().flatten();
        if !is_same_vm(before, &after)
            || after_run.as_ref() != Some(&run)
            || after_authority != authority
        {
            let mut status = unavailable(
                &spec.mounts,
                MountStatusAvailability::Stale,
                Some(MountErrorCode::BindingUnavailable),
            );
            for (progress, authority) in status.mounts.iter_mut().zip(&after_authority) {
                if let Some(code) = authority.error {
                    progress.error = Some(firemage_mount_types::MountProgressError::new(code));
                }
            }
            return Ok(status);
        }
        let status = match guest {
            Ok(guest) => joined(&spec.mounts, &authority, &run, &guest),
            Err(_) => unavailable(
                &spec.mounts,
                MountStatusAvailability::Unavailable,
                Some(MountErrorCode::BindingUnavailable),
            ),
        };
        status.ensure_valid().map_err(anyhow::Error::msg)?;
        Ok(status)
    }
}

// Older stored specs may exceed new admission limits; reads still return a bounded view.
pub(super) fn bounded(status: VmMountStatus) -> anyhow::Result<VmMountStatus> {
    status.ensure_valid().map_err(anyhow::Error::msg)?;
    if serde_json::to_vec(&status)?.len() + std::mem::size_of::<u32>()
        <= firemage_mount_types::MAX_PUBLIC_MOUNT_STATUS_BYTES
    {
        return Ok(status);
    }
    Ok(VmMountStatus {
        availability: if status.availability == MountStatusAvailability::Current {
            MountStatusAvailability::Unavailable
        } else {
            status.availability
        },
        ..Default::default()
    })
}

pub(super) fn is_same_vm(a: &firemage_orm::vms::Model, b: &firemage_orm::vms::Model) -> bool {
    a.id == b.id
        && a.owner_id == b.owner_id
        && a.spec == b.spec
        && a.state == b.state
        && a.pid == b.pid
        && a.process_start == b.process_start
}
