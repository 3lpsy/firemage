use super::boot::{Boot, read_boot_record};
use crate::Runtime;
use firemage_mount_types::MountRunPhase;
use firemage_wire::VmSpec;

fn ensure_snapshot_mounts(spec: &VmSpec, record: Option<&Boot>) -> anyhow::Result<()> {
    let control = record.is_some_and(|record| record.control);
    firemage_errors::ensure_state!(
        !control || spec.is_provisioned(),
        "snapshot has a running guest agent; enable guest_agent to restore it"
    );
    firemage_errors::ensure_state!(
        !spec.guest_agent || control,
        "snapshot has no guest agent; disable guest_agent or start a fresh VM"
    );
    if spec.mounts.is_empty() {
        return Ok(());
    }
    let record = record.ok_or_else(|| {
        firemage_errors::conflict!("mounted snapshot requires version 2 mount control")
    })?;
    record.ensure_valid()?;
    let run = record.mount_run.as_ref().ok_or_else(|| {
        firemage_errors::conflict!("legacy mounted snapshots require a fresh compatible boot")
    })?;
    firemage_errors::ensure_state!(
        run.phase == MountRunPhase::Suspended && run.freeze_owner.is_some(),
        "mounted snapshot lacks owned suspension"
    );
    let status = record
        .status
        .as_ref()
        .ok_or_else(|| firemage_errors::conflict!("mounted snapshot has no saved bindings"))?;
    firemage_errors::ensure_state!(
        status.mounts.len() == spec.mounts.len()
            && spec.mounts.iter().all(|attachment| status
                .mounts
                .iter()
                .any(|binding| attachment.is_data_binding_equal(&binding.config.attachment))),
        "mounted snapshot binding identity differs from its target"
    );
    Ok(())
}

impl Runtime {
    // Validate the saved contract before installing its files or launching a restored VMM.
    pub(crate) fn ensure_mount_snapshot_control(
        &self,
        spec: &VmSpec,
        value: Option<&serde_json::Value>,
    ) -> anyhow::Result<()> {
        let record: Option<Boot> = value
            .map(|value| serde_json::from_value(value.clone()))
            .transpose()?;
        ensure_snapshot_mounts(spec, record.as_ref())
    }

    pub(crate) fn ensure_mount_snapshot_file(
        &self,
        spec: &VmSpec,
        path: &std::path::Path,
    ) -> anyhow::Result<()> {
        match read_boot_record(path) {
            Ok(record) => ensure_snapshot_mounts(spec, Some(&record)),
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound) =>
            {
                ensure_snapshot_mounts(spec, None)
            }
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests;
