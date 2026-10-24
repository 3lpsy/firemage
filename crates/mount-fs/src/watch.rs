use crate::sys;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    time::{Duration, Instant},
};

pub(crate) struct Watcher {
    fd: Option<OwnedFd>,
    directories: BTreeMap<Vec<u8>, (u64, u64, i32)>,
    visited: BTreeSet<Vec<u8>>,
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
            visited: BTreeSet::new(),
            last_scan: Instant::now(),
            content_scan: false,
            dirty: true,
            complete: true,
        };
        watcher.directory(b"", root);
        watcher
    }
    pub fn invalidate(&mut self) {
        self.dirty = true;
    }
    /// Returns whether the scan must discard cached content digests.
    pub fn begin_scan(&mut self) -> bool {
        let invalidate =
            self.dirty || !self.complete || self.last_scan.elapsed() >= Duration::from_secs(30);
        // Events arriving after this drain survive completion, including failed scan attempts.
        let drained = self.drain();
        let invalidate = invalidate || drained.as_ref().map_or(true, |changed| *changed);
        self.visited.clear();
        self.complete = self.fd.is_some() && drained.is_ok();
        self.dirty = true;
        self.content_scan = invalidate;
        invalidate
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
        let name =
            sys::cstring(format!("/proc/self/fd/{}", directory.as_raw_fd()).as_bytes()).unwrap();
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
        if let Some((_, _, old)) = self
            .directories
            .insert(path.to_vec(), (stat.st_dev, stat.st_ino, watch))
            && old != watch
        {
            unsafe {
                libc::inotify_rm_watch(fd.as_raw_fd(), old);
            }
        }
    }
    pub fn finish_scan(&mut self, has_skips: bool) {
        if let Some(fd) = &self.fd {
            self.directories.retain(|path, (_, _, watch)| {
                if self.visited.contains(path) {
                    true
                } else {
                    unsafe {
                        libc::inotify_rm_watch(fd.as_raw_fd(), *watch);
                    }
                    false
                }
            });
        }
        self.dirty = has_skips || !self.complete || self.drain().unwrap_or(true);
        // Only a clean content scan earns a new audit interval; metadata-only scans do not.
        if std::mem::take(&mut self.content_scan) && !self.dirty {
            self.last_scan = Instant::now();
        }
    }
    pub fn is_dirty(&mut self) -> io::Result<bool> {
        self.dirty |= self.last_scan.elapsed() >= Duration::from_secs(30) || self.drain()?;
        Ok(self.dirty)
    }
    fn drain(&mut self) -> io::Result<bool> {
        let Some(fd) = &self.fd else { return Ok(true) };
        let mut buffer = [0u8; 65536];
        let mut changed = false;
        // A continuously busy producer must not keep status/control calls draining forever.
        for _ in 0..16 {
            let read =
                unsafe { libc::read(fd.as_raw_fd(), buffer.as_mut_ptr().cast(), buffer.len()) };
            if read > 0 {
                changed = true;
                let mut offset = 0usize;
                while offset + std::mem::size_of::<libc::inotify_event>() <= read as usize {
                    let event = unsafe {
                        std::ptr::read_unaligned(
                            buffer.as_ptr().add(offset).cast::<libc::inotify_event>(),
                        )
                    };
                    #[cfg(feature = "benchmark-faults")]
                    if event.mask & libc::IN_Q_OVERFLOW != 0 {
                        firemage_mount_sync::benchmark::checkpoint("watch-overflow-observed", None);
                    }
                    if event.mask & libc::IN_IGNORED != 0 {
                        self.directories
                            .retain(|_, (_, _, watch)| *watch != event.wd);
                    }
                    offset += std::mem::size_of::<libc::inotify_event>() + event.len as usize;
                }
                continue;
            }
            if read == 0 {
                return Ok(true);
            }
            let error = io::Error::last_os_error();
            match error.kind() {
                io::ErrorKind::WouldBlock => return Ok(changed),
                io::ErrorKind::Interrupted => continue,
                _ => return Err(error),
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
#[path = "tests/watch_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/watch_content_tests.rs"]
mod content_tests;
