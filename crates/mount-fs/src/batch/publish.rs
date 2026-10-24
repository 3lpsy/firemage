use super::{BatchStaging, prepared::PreparedFile};
use crate::{FilesystemEndpoint, sys};
use firemage_mount_types::RelativePath;
use std::{ffi::CStr, io, os::fd::AsRawFd};

impl FilesystemEndpoint {
    pub(crate) fn publish_batch_file(
        &mut self,
        path: &RelativePath,
        batch: &BatchStaging<'_>,
        slot: &CStr,
        prepared: Option<&PreparedFile>,
    ) -> io::Result<()> {
        if let Some(context) = &self.operation {
            context.checkpoint()?;
        }
        self.ensure_expected(path, None)?;
        let (parent, name) = sys::parent(&self.root, path.as_bytes())?;
        batch.barrier.ensure_parent(&parent)?;
        batch.barrier.ensure_current(&self.root)?;
        if let Some(prepared) = prepared {
            prepared.ensure_current(batch.staging, self.operation.as_ref())?;
        }
        batch
            .staging
            .publish_slot(slot, &sys::cstring(&name)?, libc::RENAME_NOREPLACE)
            .map_err(crate::races::created)?;
        self.record_file_install(path, parent.as_raw_fd(), &name)
    }

    pub(crate) fn record_file_install(
        &mut self,
        path: &RelativePath,
        parent: i32,
        name: &[u8],
    ) -> io::Result<()> {
        let stat = sys::stat_at(parent, name)?;
        self.fresh
            .insert(path.clone(), (stat.st_dev, stat.st_ino, 1));
        // A newly installed inode needs no group proof; discard any identity reused by the filesystem.
        let key = (stat.st_dev, stat.st_ino);
        self.hardlinks.remove(&key);
        self.members.remove(&key);
        self.leaders.remove(&key);
        Ok(())
    }
}
