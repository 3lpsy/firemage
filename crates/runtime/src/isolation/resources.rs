use crate::Runtime;
use anyhow::Context;
use firemage_wire::{IsolationMode, VmSpec};
use std::path::{Path, PathBuf};
impl Runtime {
    /// Path Firecracker opens for a staged asset: jails see hard links under /resources.
    pub(crate) fn resource_location(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        name: &str,
    ) -> PathBuf {
        if spec.security.mode == IsolationMode::Jailed {
            Path::new("/resources").join(name)
        } else {
            self.directory(&row.id).join(name)
        }
    }
    /// Stages a VM-directory asset for the VMM, hard-linking it into the jail when required.
    pub(crate) async fn resource_path(
        &self,
        row: &firemage_orm::vms::Model,
        name: &str,
        writable: bool,
    ) -> anyhow::Result<PathBuf> {
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let source = self.directory(&row.id).join(name);
        self.resource_path_from(row, &spec, &source, name, writable)
            .await
    }
    /// Stages `source` (a VM-dir asset or a run clone) under the jail name `name`.
    pub(crate) async fn resource_path_from(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        source: &Path,
        name: &str,
        writable: bool,
    ) -> anyhow::Result<PathBuf> {
        if spec.security.mode != IsolationMode::Jailed {
            return Ok(source.to_path_buf());
        }
        let destination = self.jail_root(row).join("resources").join(name);
        if destination.exists() {
            tokio::fs::remove_file(&destination).await?;
        }
        firemage_errors::ensure_valid!(
            tokio::fs::symlink_metadata(source).await?.is_file(),
            "VM asset must be a regular file"
        );
        tokio::fs::hard_link(source, &destination)
            .await
            .context("jail resources must share the VM data filesystem")?;
        let (uid, gid, mode) = resource_owner(self.jail_uid(&row.id)?, writable);
        super::own_as(&destination, uid, gid, mode)?;
        Ok(self.resource_location(row, spec, name))
    }
    pub(crate) async fn jail_file_limit(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<u64> {
        let mut sizes = Vec::new();
        for name in super::writable_disks(spec) {
            sizes.push(
                tokio::fs::metadata(self.directory(&row.id).join(name))
                    .await?
                    .len(),
            );
        }
        super::file_limit(spec, sizes, self.config.serial_max_bytes())
    }
}

/// Owner, group and mode for a staged jail resource. Read-only files stay root-owned so an
/// escaped VMM cannot `chmod` them writable; it reads them through its group.
pub(super) fn resource_owner(jail_uid: u32, writable: bool) -> (u32, u32, u32) {
    if writable {
        (jail_uid, jail_uid, 0o600)
    } else {
        (0, jail_uid, 0o440)
    }
}
