use crate::Runtime;
use firemage_wire::VmSpec;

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
        if previous.rootfs == spec.rootfs
            || previous.is_rootfs_auth_edit(spec)
            || self.is_rebuilt_rootfs(&row.id, spec)
        {
            return Ok(());
        }
        firemage_errors::ensure_valid!(
            previous.is_rootfs_growth(spec),
            "existing VM rootfs cannot shrink or be replaced; change only its OCI pull credentials, increase its size_mib while stopped, or run `firemage vm rebuild` (root data is lost; volumes are kept)"
        );
        firemage_errors::ensure_state!(
            self.is_vm_stopped(row).await,
            "stop the VM before growing its root disk"
        );
        self.ensure_rootfs_size_limit(spec)?;
        self.ensure_stopped_process(row).await
    }
}
