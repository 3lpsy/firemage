#![allow(unsafe_code)]
use crate::{FilesystemEndpoint, sys};
use firemage_mount_sync::changed;
use firemage_mount_types::{Entry, EntryKind, RelativePath};
use sha2::{Digest, Sha256};
use std::io::{self, Read};
use std::os::fd::AsRawFd;

impl FilesystemEndpoint {
    pub(crate) fn apply_hardlink(
        &mut self,
        path: &RelativePath,
        expected: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<()> {
        let leader = desired
            .hardlink
            .as_ref()
            .ok_or_else(|| io::Error::other("missing hardlink target"))?;
        let (dev, ino, links) = *self
            .fresh
            .get(leader)
            .ok_or_else(|| io::Error::other("hardlink target must be a freshly installed file"))?;
        let leader_entry = self.entry(leader)?;
        let expected_mode = self.permissions.file_mode | (desired.mode & 0o111);
        let expected_xattrs: std::collections::BTreeMap<_, _> = desired
            .xattrs
            .iter()
            .filter(|(name, _)| self.permissions.xattrs.contains(name))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        if leader_entry.kind != desired.kind
            || leader_entry.mode != expected_mode
            || leader_entry.xattrs != expected_xattrs
            || leader_entry.hardlink.is_some()
        {
            return Err(io::Error::other("hardlink metadata differs from leader"));
        }
        let EntryKind::File { size, digest } = desired.kind else {
            return Err(io::Error::other("hardlink must refer to a regular file"));
        };
        let mut hasher = Sha256::new();
        let count = io::copy(&mut input.take(size + 1), &mut hasher)?;
        let actual: [u8; 32] = hasher.finalize().into();
        if count != size || digest != actual {
            return Err(io::Error::other("hardlink transfer content mismatch"));
        }
        let (from, source) = sys::parent(&self.root, leader.as_bytes())?;
        let source = sys::cstring(&source)?;
        let stat = sys::stat_at(from.as_raw_fd(), source.as_bytes())?;
        if (stat.st_dev, stat.st_ino, stat.st_nlink) != (dev, ino, links) {
            return Err(changed("hardlink leader changed"));
        }
        let (to, name) = sys::parent(&self.root, path.as_bytes())?;
        let name = sys::cstring(&name)?;
        let staging = crate::staging::Staging::create(to.as_raw_fd())?;
        let temp = staging.entry();
        sys::cvt(unsafe {
            libc::linkat(
                from.as_raw_fd(),
                source.as_ptr(),
                staging.directory.as_raw_fd(),
                temp.as_ptr(),
                0,
            )
        })?;
        (|| {
            let linked = sys::stat_at(staging.directory.as_raw_fd(), temp.to_bytes())?;
            if (linked.st_dev, linked.st_ino, linked.st_nlink) != (dev, ino, links + 1) {
                return Err(changed("hardlink changed during creation"));
            }
            self.ensure_expected(path, expected)?;
            let previous = if expected.is_some() {
                sys::stat_at(to.as_raw_fd(), name.as_bytes()).ok()
            } else {
                None
            };
            let flags = if expected.is_none() {
                libc::RENAME_NOREPLACE
            } else {
                0
            };
            staging
                .commit(&name, flags)
                .map_err(crate::races::created)?;
            if let Some(previous) = previous {
                self.removed_inode(&previous, path);
            }
            self.fresh.insert(leader.clone(), (dev, ino, links + 1));
            self.hardlinks.insert((dev, ino), links + 1);
            self.members
                .entry((dev, ino))
                .or_insert_with(|| std::collections::BTreeSet::from([leader.clone()]))
                .insert(path.clone());
            self.leaders.insert((dev, ino), leader.clone());
            Ok(())
        })()
    }
}
