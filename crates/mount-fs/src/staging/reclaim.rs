#![allow(unsafe_code)]
use super::{MARKER, layout::Layout};
use crate::sys;
use firemage_mount_sync::changed;
use std::{collections::BTreeMap, io, os::fd::AsRawFd};

pub(crate) fn reclaim_with_checkpoint(
    root: i32,
    parent: i32,
    name: &[u8],
    max_entries: usize,
    checkpoint: &mut dyn FnMut() -> io::Result<()>,
) -> io::Result<bool> {
    reclaim_with_visit(root, parent, name, max_entries, checkpoint, &mut |_, _| {
        Ok(())
    })
}

pub(super) fn reclaim_with_visit(
    root: i32,
    parent: i32,
    name: &[u8],
    max_entries: usize,
    checkpoint: &mut dyn FnMut() -> io::Result<()>,
    visit: &mut impl FnMut(&[u8], Option<&[u8]>) -> io::Result<()>,
) -> io::Result<bool> {
    if !name.starts_with(b".firemage-stage-") {
        return Ok(false);
    }
    let stat = sys::stat_at(parent, name)?;
    if stat.st_mode & libc::S_IFMT != libc::S_IFDIR || stat.st_uid != unsafe { libc::geteuid() } {
        return Ok(false);
    }
    let dir = sys::open_beneath(parent, name, libc::O_RDONLY | libc::O_DIRECTORY)?;
    let opened = sys::stat(dir.as_raw_fd())?;
    if (opened.st_dev, opened.st_ino) != (stat.st_dev, stat.st_ino) {
        return Err(changed("staging directory changed before cleanup"));
    }
    let mut marker = [0u8; 320];
    let size = unsafe {
        libc::fgetxattr(
            dir.as_raw_fd(),
            MARKER.as_ptr().cast(),
            marker.as_mut_ptr().cast(),
            marker.len(),
        )
    };
    let Some(layout) = (size >= 0)
        .then(|| Layout::parse(&marker[..size as usize], name))
        .flatten()
    else {
        return Ok(false);
    };
    let names = sys::list_bounded(dir.as_raw_fd(), layout.count() + 1, checkpoint)?;
    if names.len() > layout.count() || names.iter().any(|name| !layout.is_allowed(name)) {
        return Ok(false);
    }
    let mut targets = BTreeMap::new();
    let mut slots = Vec::with_capacity(names.len());
    for slot in &names {
        checkpoint()?;
        let child = sys::stat_at(dir.as_raw_fd(), slot)?;
        let regular = child.st_mode & libc::S_IFMT == libc::S_IFREG;
        let legacy_link =
            matches!(layout, Layout::Single) && child.st_mode & libc::S_IFMT == libc::S_IFLNK;
        if !regular && !legacy_link {
            return Ok(false);
        }
        if regular
            && targets
                .insert((child.st_dev, child.st_ino), child)
                .is_some()
        {
            return Ok(false);
        }
        slots.push((slot, child));
    }
    super::links::ensure_internal(root, &targets, max_entries, checkpoint, visit)?;
    for (slot, expected) in &slots {
        checkpoint()?;
        if !sys::is_same(expected, &sys::stat_at(dir.as_raw_fd(), slot)?) {
            return Err(changed("staging entry changed before cleanup"));
        }
    }
    for (slot, expected) in slots {
        checkpoint()?;
        if !sys::is_same(&expected, &sys::stat_at(dir.as_raw_fd(), slot)?) {
            return Err(changed("staging entry changed during cleanup"));
        }
        sys::cvt(unsafe { libc::unlinkat(dir.as_raw_fd(), sys::cstring(slot)?.as_ptr(), 0) })?;
    }
    let current = sys::stat_at(parent, name)?;
    if (current.st_dev, current.st_ino) != (stat.st_dev, stat.st_ino) {
        return Err(changed("staging directory changed during cleanup"));
    }
    sys::cvt(unsafe { libc::unlinkat(parent, sys::cstring(name)?.as_ptr(), libc::AT_REMOVEDIR) })?;
    sys::sync(parent)?;
    Ok(true)
}

#[cfg(test)]
pub(crate) fn reclaim(root: i32, parent: i32, name: &[u8], max_entries: usize) -> io::Result<bool> {
    reclaim_with_checkpoint(root, parent, name, max_entries, &mut || Ok(()))
}
