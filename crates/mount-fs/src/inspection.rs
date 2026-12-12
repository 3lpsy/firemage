use crate::{FilesystemEndpoint, sys};
use firemage_mount_sync::{changed, endpoint_context};
use firemage_mount_types::{Entry, EntryKind, RelativePath};
use std::{collections::BTreeMap, io, os::fd::AsRawFd};
impl FilesystemEndpoint {
    /// Inspects one entry; errors name the path and keep their kind for retries and NotFound.
    pub(crate) fn entry(&self, path: &RelativePath) -> io::Result<Entry> {
        self.entry_with_proof(path, &self.hardlinks, &self.leaders)
    }

    pub(crate) fn entry_with_proof(
        &self,
        path: &RelativePath,
        hardlinks: &BTreeMap<(u64, u64), u64>,
        leaders: &BTreeMap<(u64, u64), RelativePath>,
    ) -> io::Result<Entry> {
        // Read and mutation guards need current bytes before a watcher has been polled.
        self.hashes.borrow_mut().remove(path);
        self.entry_with_progress(path, hardlinks, leaders, &mut || Ok(()))
    }

    pub(crate) fn entry_with_progress(
        &self,
        path: &RelativePath,
        hardlinks: &BTreeMap<(u64, u64), u64>,
        leaders: &BTreeMap<(u64, u64), RelativePath>,
        report: &mut dyn FnMut() -> io::Result<()>,
    ) -> io::Result<Entry> {
        self.inspect(path, hardlinks, leaders, report)
            .map_err(|error| {
                let error = if matches!(
                    error.raw_os_error(),
                    Some(libc::ELOOP | libc::EXDEV | libc::ENAMETOOLONG)
                ) {
                    io::Error::new(io::ErrorKind::Unsupported, error)
                } else {
                    error
                };
                endpoint_context(error, path)
            })
    }

    fn inspect(
        &self,
        path: &RelativePath,
        hardlinks: &BTreeMap<(u64, u64), u64>,
        leaders: &BTreeMap<(u64, u64), RelativePath>,
        report: &mut dyn FnMut() -> io::Result<()>,
    ) -> io::Result<Entry> {
        let (parent, name) = sys::parent(&self.root, path.as_bytes())?;
        let before = sys::stat_at(parent.as_raw_fd(), &name)?;
        let kind = match before.st_mode & libc::S_IFMT {
            libc::S_IFDIR => EntryKind::Directory,
            libc::S_IFLNK => {
                let target = sys::read_link(parent.as_raw_fd(), &name)?;
                let target = self.normalize_link(path, &target).map_err(changed)?;
                EntryKind::Symlink { target }
            }
            libc::S_IFREG => {
                Self::ensure_link_proof(&before, hardlinks)?;
                if before.st_size < 0 || before.st_size as u64 > self.limits.max_file_bytes {
                    return Err(io::Error::new(
                        io::ErrorKind::FileTooLarge,
                        "mount file size limit exceeded",
                    ));
                }
                let mut file = sys::file(sys::open_beneath(
                    self.root.as_raw_fd(),
                    path.as_bytes(),
                    libc::O_RDONLY | libc::O_NONBLOCK,
                )?);
                let opened = sys::stat(file.as_raw_fd())?;
                if !sys::is_same(&before, &opened) {
                    return Err(changed("file changed during mount scan"));
                }
                EntryKind::File {
                    size: before.st_size as u64,
                    digest: self.file_digest(path, &mut file, &opened, report)?,
                }
            }
            // Scans skip special files, so one here was swapped in since; a rescan skips it.
            _ => {
                return Err(changed("special file replaced an observed entry"));
            }
        };
        if !sys::is_same(&before, &sys::stat_at(parent.as_raw_fd(), &name)?) {
            return Err(changed("entry changed during mount scan"));
        }
        let modified_ns = before
            .st_mtime
            .checked_mul(1_000_000_000)
            .and_then(|v| v.checked_add(before.st_mtime_nsec));
        let hardlink = if before.st_mode & libc::S_IFMT == libc::S_IFREG {
            leaders
                .get(&(before.st_dev, before.st_ino))
                .filter(|leader| *leader != path)
                .cloned()
        } else {
            None
        };
        let xattrs =
            if self.permissions.xattrs.is_empty() || matches!(kind, EntryKind::Symlink { .. }) {
                BTreeMap::new()
            } else {
                let fd = sys::open_beneath(
                    self.root.as_raw_fd(),
                    path.as_bytes(),
                    libc::O_RDONLY | libc::O_NONBLOCK,
                )?;
                let opened = sys::stat(fd.as_raw_fd())?;
                if !sys::is_same(&before, &opened) {
                    return Err(changed("file changed before extended-attribute read"));
                }
                if matches!(kind, EntryKind::File { .. }) {
                    Self::ensure_link_proof(&opened, hardlinks)?;
                }
                let attributes = self.read_xattrs(fd.as_raw_fd())?;
                if !sys::is_same(&opened, &sys::stat(fd.as_raw_fd())?)
                    || !sys::is_same(&before, &sys::stat_at(parent.as_raw_fd(), &name)?)
                {
                    return Err(changed("entry changed during extended-attribute read"));
                }
                attributes
            };
        Ok(Entry {
            xattrs,
            kind,
            mode: before.st_mode & 0o777,
            hardlink,
            modified_ns,
        })
    }
}
