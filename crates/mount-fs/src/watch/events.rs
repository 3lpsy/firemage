#![allow(unsafe_code)]
use super::{MAX_PENDING_PATHS, Watcher};
use std::{io, os::fd::AsRawFd};

// Reads inotify events into the paths the next scan re-hashes.
impl Watcher {
    /// Records queued events; false when some may still be unread.
    pub(super) fn drain(&mut self) -> io::Result<bool> {
        let Some(fd) = self.fd.as_ref().map(AsRawFd::as_raw_fd) else {
            return Ok(false);
        };
        let mut buffer = [0u8; 65536];
        let header = std::mem::size_of::<libc::inotify_event>();
        // A continuously busy producer must not keep status/control calls draining forever.
        for _ in 0..16 {
            let read = unsafe { libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) };
            if read > 0 {
                self.dirty = true;
                let read = read as usize;
                let mut offset = 0usize;
                while offset + header <= read {
                    let event = unsafe {
                        std::ptr::read_unaligned(
                            buffer.as_ptr().add(offset).cast::<libc::inotify_event>(),
                        )
                    };
                    let start = offset + header;
                    let name = &buffer[start..(start + event.len as usize).min(read)];
                    let name = &name[..name.iter().position(|b| *b == 0).unwrap_or(name.len())];
                    #[cfg(feature = "benchmark-faults")]
                    if event.mask & libc::IN_Q_OVERFLOW != 0 {
                        firemage_mount_sync::benchmark::checkpoint("watch-overflow-observed", None);
                    }
                    self.record(event.wd, event.mask, name);
                    offset = start + event.len as usize;
                }
                continue;
            }
            if read == 0 {
                return Ok(false);
            }
            let error = io::Error::last_os_error();
            match error.kind() {
                io::ErrorKind::WouldBlock => return Ok(true),
                io::ErrorKind::Interrupted => continue,
                _ => return Err(error),
            }
        }
        Ok(false)
    }
    fn record(&mut self, watch: i32, mask: u32, name: &[u8]) {
        if mask & libc::IN_IGNORED != 0 {
            self.paths.remove(&watch);
            let before = self.directories.len();
            self.directories.retain(|_, (_, _, other)| *other != watch);
            // A watch removed under a directory still in the tree lost its events until rewatched.
            if self.directories.len() != before {
                self.is_all_pending = true;
                self.pending.clear();
            }
            return;
        }
        if self.is_all_pending {
            return;
        }
        // Overflow carries no descriptor; a moved or deleted directory leaves stale paths.
        let lost =
            libc::IN_Q_OVERFLOW | libc::IN_UNMOUNT | libc::IN_DELETE_SELF | libc::IN_MOVE_SELF;
        let Some(directory) = self.paths.get(&watch).filter(|_| mask & lost == 0) else {
            self.is_all_pending = true;
            self.pending.clear();
            return;
        };
        // A directory's own metadata holds no digest; its files raise their own events.
        if name.is_empty() {
            return;
        }
        if self.pending.len() >= MAX_PENDING_PATHS {
            self.is_all_pending = true;
            self.pending.clear();
            return;
        }
        let mut path = directory.clone();
        if !path.is_empty() {
            path.push(b'/');
        }
        path.extend_from_slice(name);
        self.pending.insert(path);
    }
}
