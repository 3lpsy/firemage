#![allow(unsafe_code)]
use crate::sys;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    time::{Duration, Instant},
};

/// Named paths one scan may drop; a larger burst drops every digest instead.
const MAX_PENDING_PATHS: usize = 4096;

/// The cached digests a scan discards before it compares files.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Invalidation {
    /// Every digest: the audit is due, or an event was lost or names no known directory.
    All,
    /// The paths inotify named since the last scan, and everything beneath them.
    Paths(BTreeSet<Vec<u8>>),
}

pub(crate) struct Watcher {
    fd: Option<OwnedFd>,
    directories: BTreeMap<Vec<u8>, (u64, u64, i32)>,
    // Kept after a watch is removed until its IN_IGNORED arrives, so late events still resolve.
    paths: BTreeMap<i32, Vec<u8>>,
    visited: BTreeSet<Vec<u8>>,
    pending: BTreeSet<Vec<u8>>,
    is_all_pending: bool,
    audit: Duration,
    last_scan: Instant,
    content_scan: bool,
    dirty: bool,
    complete: bool,
}

impl Watcher {
    pub fn new(root: &OwnedFd) -> Self {
        let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) };
        let mut watcher = Self {
            fd: (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) }),
            directories: BTreeMap::new(),
            paths: BTreeMap::new(),
            visited: BTreeSet::new(),
            pending: BTreeSet::new(),
            is_all_pending: true,
            audit: firemage_mount_types::DEFAULT_AUDIT_INTERVAL,
            last_scan: Instant::now(),
            content_scan: false,
            dirty: true,
            complete: true,
        };
        watcher.directory(b"", root);
        watcher
    }
    pub fn set_audit(&mut self, audit: Duration) {
        self.audit = audit;
    }
    pub fn invalidate(&mut self) {
        self.dirty = true;
        self.is_all_pending = true;
    }
    /// The digests this scan must discard. Only a scan that discards all of them and ends
    /// clean starts a new audit interval.
    pub fn begin_scan(&mut self) -> Invalidation {
        let audit = self.last_scan.elapsed() >= self.audit;
        // Events arriving after this drain survive completion, including failed scan attempts.
        let drained = self.drain();
        // A content scan that did not finish repeats as one, so a failed audit is retried.
        let all = std::mem::take(&mut self.is_all_pending)
            || self.content_scan
            || audit
            || !self.complete
            || !matches!(drained, Ok(true));
        let paths = std::mem::take(&mut self.pending);
        self.visited.clear();
        self.complete = self.fd.is_some() && drained.is_ok();
        self.dirty = true;
        self.content_scan = all;
        if all {
            Invalidation::All
        } else {
            Invalidation::Paths(paths)
        }
    }
    pub fn directory(&mut self, path: &[u8], directory: &OwnedFd) {
        self.visited.insert(path.to_vec());
        let Ok(stat) = sys::stat(directory.as_raw_fd()) else {
            self.complete = false;
            return;
        };
        if self
            .directories
            .get(path)
            .is_some_and(|(dev, ino, _)| *dev == stat.st_dev && *ino == stat.st_ino)
        {
            return;
        }
        let Some(fd) = &self.fd else {
            self.complete = false;
            return;
        };
        // This proc link names an already-confined descriptor, never a user-controlled path.
        let Ok(name) = sys::cstring(format!("/proc/self/fd/{}", directory.as_raw_fd()).as_bytes())
        else {
            self.complete = false;
            return;
        };
        let mask = libc::IN_CREATE
            | libc::IN_DELETE
            | libc::IN_MODIFY
            | libc::IN_ATTRIB
            | libc::IN_CLOSE_WRITE
            | libc::IN_MOVED_FROM
            | libc::IN_MOVED_TO
            | libc::IN_MOVE_SELF
            | libc::IN_DELETE_SELF
            | libc::IN_ONLYDIR;
        let watch = unsafe { libc::inotify_add_watch(fd.as_raw_fd(), name.as_ptr(), mask) };
        if watch < 0 {
            self.complete = false;
            return;
        }
        // A moved directory keeps its watch, so the new path takes over the same descriptor.
        self.paths.insert(watch, path.to_vec());
        if let Some((_, _, old)) = self
            .directories
            .insert(path.to_vec(), (stat.st_dev, stat.st_ino, watch))
            && old != watch
        {
            self.release(old);
        }
    }
    pub fn finish_scan(&mut self, has_skips: bool) {
        let mut removed = Vec::new();
        self.directories.retain(|path, (_, _, watch)| {
            let is_kept = self.visited.contains(path);
            if !is_kept {
                removed.push(*watch);
            }
            is_kept
        });
        for watch in removed {
            self.release(watch);
        }
        // Directories a watch could not cover wait for the audit, not a full rescan every tick;
        // `begin_scan` still discards digests while any is missing.
        self.dirty = has_skips;
        if !matches!(self.drain(), Ok(true)) {
            self.dirty = true;
        }
        // Only a clean content scan earns a new audit interval; metadata-only scans do not.
        if std::mem::take(&mut self.content_scan) && !self.dirty {
            self.last_scan = Instant::now();
        }
    }
    pub fn is_dirty(&mut self) -> io::Result<bool> {
        if self.last_scan.elapsed() >= self.audit || !self.drain()? {
            self.dirty = true;
        }
        Ok(self.dirty)
    }
    // Removes a watch no remaining directory shares; a moved directory reuses its descriptor.
    fn release(&mut self, watch: i32) {
        if let Some(fd) = &self.fd
            && !self
                .directories
                .values()
                .any(|(_, _, other)| *other == watch)
        {
            unsafe {
                libc::inotify_rm_watch(fd.as_raw_fd(), watch);
            }
        }
    }
}

mod events;

#[cfg(test)]
mod tests;
