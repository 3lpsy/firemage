use crate::Runtime;
use firemage_wire::{Asset, VmSpec};
use serde::{Deserialize, Serialize};
use std::{io::Read, path::Path};

pub(super) const NEXT_DISK: &str = "rootfs-next.ext4";
pub(super) const NEXT_RECORD: &str = "rootfs-next.json";
const MAX_RECORD_BYTES: u64 = 64 * 1024;

/// What a rebuilt root disk was made from. It replaces `rootfs.ext4` once a spec with the
/// same rootfs is saved; anything else discards it.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NextRecord {
    pub rootfs: serde_json::Value,
    /// `oci-init-version` content of the rebuilt disk; `None` removes the file.
    pub init: Option<String>,
}

impl NextRecord {
    pub(super) fn of(spec: &VmSpec) -> anyhow::Result<Self> {
        Ok(Self {
            rootfs: serde_json::to_value(&spec.rootfs)?,
            init: matches!(spec.rootfs, Some(Asset::Oci { .. }))
                .then(|| firemage_assets::OCI_INIT_VERSION.into()),
        })
    }
    fn is_for(&self, spec: &VmSpec) -> bool {
        serde_json::to_value(&spec.rootfs).is_ok_and(|rootfs| rootfs == self.rootfs)
    }
}

impl Runtime {
    // The record of a complete rebuilt disk; a disk without a valid record is unfinished.
    fn next_record(&self, id: &str) -> Option<NextRecord> {
        use std::os::unix::fs::OpenOptionsExt;
        let directory = self.directory(id);
        let disk = std::fs::symlink_metadata(directory.join(NEXT_DISK)).ok()?;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(directory.join(NEXT_RECORD))
            .ok()?;
        let mut bytes = Vec::new();
        file.take(MAX_RECORD_BYTES).read_to_end(&mut bytes).ok()?;
        disk.is_file()
            .then(|| serde_json::from_slice(&bytes).ok())
            .flatten()
    }

    /// Whether a rebuilt disk made from exactly `spec.rootfs` waits to replace the root disk.
    pub(crate) fn is_rebuilt_rootfs(&self, id: &str, spec: &VmSpec) -> bool {
        self.next_record(id)
            .is_some_and(|record| record.is_for(spec))
    }

    /// `oci-init-version` of the root disk, or of the rebuilt disk that will replace it.
    pub(crate) fn prepared_init_version(&self, id: &str, spec: &VmSpec) -> Option<Vec<u8>> {
        match self.next_record(id) {
            Some(record) if record.is_for(spec) => record.init.map(String::into_bytes),
            _ => std::fs::read(self.directory(id).join("oci-init-version")).ok(),
        }
    }

    /// Swaps in a rebuilt disk made for `spec.rootfs`, discards any other, and removes
    /// interrupted `*.partial` files. Callers hold the VM lock.
    pub(crate) async fn settle_rebuild(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        self.ensure_no_pending_restore(&row.id)?;
        let directory = self.directory(&row.id);
        if !directory.exists() {
            return Ok(());
        }
        let mut entries = tokio::fs::read_dir(&directory).await?;
        while let Some(entry) = entries.next_entry().await? {
            if entry.path().extension().is_some_and(|ext| ext == "partial") {
                remove(&entry.path()).await?;
            }
        }
        if let Some(record) = self
            .next_record(&row.id)
            .filter(|record| record.is_for(spec))
        {
            let _resize = firemage_assets::lock_ext4_resize(&directory.join("rootfs.ext4"))?;
            self.invalidate_raw_snapshots(&row.id)?;
            // The version goes first: until the rename, the record survives a crash to redo both.
            let version = directory.join("oci-init-version");
            match record.init {
                Some(init) => tokio::fs::write(&version, init).await?,
                None => remove(&version).await?,
            }
            tokio::fs::rename(directory.join(NEXT_DISK), directory.join("rootfs.ext4")).await?;
            // A jail link to the replaced disk would keep its blocks allocated.
            remove(&self.jail_root(row).join("resources/rootfs.ext4")).await?;
        }
        remove(&directory.join(NEXT_DISK)).await?;
        remove(&directory.join(NEXT_RECORD)).await
    }

    pub(super) async fn discard_rebuild(&self, id: &str) -> anyhow::Result<()> {
        let directory = self.directory(id);
        remove(&directory.join(NEXT_DISK)).await?;
        remove(&directory.join(NEXT_RECORD)).await
    }
}

async fn remove(path: &Path) -> anyhow::Result<()> {
    match tokio::fs::remove_file(path).await {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}
