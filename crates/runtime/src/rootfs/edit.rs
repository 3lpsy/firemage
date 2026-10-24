use crate::Runtime;
use firemage_wire::{Asset, VmSpec};

impl Runtime {
    pub(crate) async fn ensure_rootfs_edit(
        &self,
        row: &firemage_orm::vms::Model,
        previous: &VmSpec,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        if spec.kind().is_job() {
            return Ok(());
        }
        let path = self.directory(&row.id).join("rootfs.ext4");
        match std::fs::symlink_metadata(&path) {
            Ok(metadata) => anyhow::ensure!(metadata.is_file(), "root disk must be a regular file"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        }
        if serde_json::to_value(&previous.rootfs)? == serde_json::to_value(&spec.rootfs)?
            || self.is_rebuilt_rootfs(&row.id, spec)
        {
            return Ok(());
        }
        anyhow::ensure!(
            is_size_increase(previous, spec)?,
            "existing VM rootfs cannot shrink or be replaced; increase only its OCI size_mib, or run `firemage vm rebuild` (root data is lost; volumes are kept)"
        );
        anyhow::ensure!(
            self.is_vm_stopped(row).await,
            "stop the VM before growing its root disk"
        );
        self.ensure_rootfs_size_limit(spec)?;
        self.ensure_stopped_process(row).await
    }
}

fn is_size_increase(previous: &VmSpec, spec: &VmSpec) -> anyhow::Result<bool> {
    if !previous.is_managed_oci() || !spec.is_managed_oci() {
        return Ok(false);
    }
    let (
        Some(Asset::Oci {
            size_mib: before, ..
        }),
        Some(Asset::Oci {
            size_mib: after, ..
        }),
    ) = (&previous.rootfs, &spec.rootfs)
    else {
        return Ok(false);
    };
    let mut expected = previous.rootfs.clone();
    if let Some(Asset::Oci { size_mib, .. }) = &mut expected {
        *size_mib = *after;
    }
    Ok(after > before && serde_json::to_value(expected)? == serde_json::to_value(&spec.rootfs)?)
}
