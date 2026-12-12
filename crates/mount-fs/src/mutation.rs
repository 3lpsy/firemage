#![allow(unsafe_code)]
use crate::{FilesystemEndpoint, sys};
use firemage_mount_types::{Entry, EntryKind, RelativePath};
use std::io::{self, Read};
use std::os::fd::AsRawFd;

impl FilesystemEndpoint {
    pub(crate) fn apply_entry(
        &mut self,
        path: &RelativePath,
        expected: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<()> {
        self.apply_entry_with_batch(path, expected, desired, input, None)
    }

    pub(crate) fn apply_entry_with_batch(
        &mut self,
        path: &RelativePath,
        expected: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
        batch: Option<&crate::batch::BatchStaging<'_>>,
    ) -> io::Result<()> {
        desired
            .ensure_valid(path, self.limits.max_file_bytes)
            .map_err(io::Error::other)?;
        if batch.is_some()
            && (expected.is_some()
                || desired.hardlink.is_some()
                || !matches!(desired.kind, EntryKind::File { .. }))
        {
            return Err(io::Error::other(
                "shared staging requires a new ordinary file",
            ));
        }
        self.ensure_expected(path, expected)?;
        if desired.hardlink.is_some() {
            return self.apply_hardlink(path, expected, desired, input);
        }
        let (parent, name) = sys::parent(&self.root, path.as_bytes())?;
        if let Some(batch) = batch {
            batch.barrier.ensure_parent(&parent)?;
        }
        let name = sys::cstring(&name)?;
        if matches!(desired.kind, EntryKind::Directory) {
            if expected.is_some_and(|e| !matches!(e.kind, EntryKind::Directory)) {
                return Err(io::Error::other(
                    "remove conflicting entry before directory creation",
                ));
            }
            if expected.is_none() {
                sys::cvt(unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) })
                    .map_err(crate::races::created)?;
            }
            let dir = sys::open_beneath(
                self.root.as_raw_fd(),
                path.as_bytes(),
                libc::O_RDONLY | libc::O_DIRECTORY,
            )?;
            self.metadata(dir.as_raw_fd(), desired, true)?;
            sys::sync(dir.as_raw_fd())?;
            return sys::sync(parent.as_raw_fd());
        }
        if expected.is_some_and(|e| matches!(e.kind, EntryKind::Directory)) {
            return Err(io::Error::other("remove directory before replacing it"));
        }
        let owned_staging;
        let staging = match batch {
            Some(batch) => batch.staging,
            None => {
                owned_staging = crate::staging::Staging::create(parent.as_raw_fd())?;
                &owned_staging
            }
        };
        let temp = staging.entry();
        (|| {
            match &desired.kind {
                EntryKind::File { .. } => {
                    let mut file = staging.open_file(temp)?;
                    self.prepare_payload(&mut file, desired, input)?;
                    file.sync_all()?;
                }
                EntryKind::Symlink { target } => {
                    self.ensure_link_chain(path, target)?;
                    let target = sys::cstring(target)?;
                    sys::cvt(unsafe {
                        libc::symlinkat(
                            target.as_ptr(),
                            staging.directory.as_raw_fd(),
                            temp.as_ptr(),
                        )
                    })?;
                }
                EntryKind::Directory => {
                    return Err(io::Error::other("cannot stage a directory as a file"));
                }
            }
            if let Some(batch) = batch {
                return self.publish_batch_file(path, batch, temp, None);
            }
            self.ensure_expected(path, expected)?;
            // NOREPLACE prevents creation from overwriting a concurrently created entry.
            let flags = if expected.is_none() {
                libc::RENAME_NOREPLACE
            } else {
                0
            };
            let previous = if expected.is_some() {
                sys::stat_at(parent.as_raw_fd(), name.as_bytes()).ok()
            } else {
                None
            };
            staging
                .commit(&name, flags)
                .map_err(crate::races::created)?;
            if let Some(previous) = previous {
                self.removed_inode(&previous, path);
            }
            if matches!(desired.kind, EntryKind::File { .. }) {
                self.record_file_install(path, parent.as_raw_fd(), name.as_bytes())?;
            }
            Ok(())
        })()
    }
}
