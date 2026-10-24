use crate::Runtime;
use firemage_mount_types::MountRunPhase;
use firemage_orm::vms;
use firemage_wire::VmSpec;

impl Runtime {
    // An unavailable VMM API must not strand the final guest flush after a daemon restart.
    pub(super) async fn recover_shutdown_mounts(&self, row: &vms::Model) -> anyhow::Result<()> {
        if self.shutdown_operation(row)?.is_none() {
            return Ok(());
        }
        let Some(run) = self.guest_mount_run_identity(row)? else {
            return Ok(());
        };
        if run.phase != MountRunPhase::Active {
            return Ok(());
        }
        match std::fs::symlink_metadata(self.directory(&row.id).join("mounts-frozen")) {
            Ok(_) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        if spec.mounts.is_empty() {
            return Ok(());
        }
        // Queue only normal passes; restore recovery may resume or thaw a suspended workload.
        self.queue_vm_mount_recovery(row, &spec).await
    }
}
