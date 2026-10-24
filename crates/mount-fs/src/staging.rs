mod layout;
mod links;
mod reclaim;

use crate::sys;
use layout::Layout;
#[cfg(test)]
use reclaim::reclaim;
pub(crate) use reclaim::reclaim_with_checkpoint;
use std::ffi::{CStr, CString};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicU64, Ordering};
static NEXT: AtomicU64 = AtomicU64::new(0);
const MARKER: &[u8] = b"user.firemage.staging\0";

// Marker versions describe owned temporary slots; a reserved name alone proves nothing.
pub(crate) struct Staging {
    parent: OwnedFd,
    pub directory: OwnedFd,
    name: CString,
    layout: Layout,
    removed: bool,
}

enum CreationError {
    Descriptor(io::Error),
    Other(io::Error),
}
impl CreationError {
    fn into_io(self) -> io::Error {
        match self {
            Self::Descriptor(error) | Self::Other(error) => error,
        }
    }
}
impl From<io::Error> for CreationError {
    fn from(error: io::Error) -> Self {
        Self::Other(error)
    }
}

impl Staging {
    pub fn create(parent: i32) -> io::Result<Self> {
        Self::create_layout(parent, Layout::Single).map_err(CreationError::into_io)
    }
    pub(crate) fn reserve_batch(parent: i32, count: usize) -> io::Result<Option<Self>> {
        if !(1..=firemage_mount_sync::MAX_BATCH_OPERATIONS).contains(&count) {
            return Err(io::Error::other("invalid staging slot count"));
        }
        match Self::create_layout(parent, Layout::Batch(count)) {
            Ok(stage) => Ok(Some(stage)),
            Err(CreationError::Descriptor(error)) if is_descriptor_pressure(&error) => Ok(None),
            Err(error) => Err(error.into_io()),
        }
    }
    fn create_layout(parent: i32, layout: Layout) -> Result<Self, CreationError> {
        Self::create_layout_with_open(parent, layout, sys::open_beneath)
    }
    fn create_layout_with_open(
        parent: i32,
        layout: Layout,
        open: impl FnOnce(i32, &[u8], i32) -> io::Result<OwnedFd>,
    ) -> Result<Self, CreationError> {
        let parent = sys::duplicate(parent).map_err(CreationError::Descriptor)?;
        let name = sys::cstring(
            format!(
                ".firemage-stage-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            )
            .as_bytes(),
        )?;
        sys::cvt(unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) })?;
        let created = sys::stat_at(parent.as_raw_fd(), name.as_bytes())?;
        let opened = open(
            parent.as_raw_fd(),
            name.as_bytes(),
            libc::O_RDONLY | libc::O_DIRECTORY,
        );
        let directory = match opened {
            Ok(directory) => {
                let opened = sys::stat(directory.as_raw_fd())?;
                ensure_created(&created, &opened)?;
                directory
            }
            Err(error) => {
                // An unproven replacement is never removed and never permits fallback.
                ensure_created(
                    &created,
                    &sys::stat_at(parent.as_raw_fd(), name.as_bytes())?,
                )?;
                sys::cvt(unsafe {
                    libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR)
                })?;
                return Err(CreationError::Descriptor(error));
            }
        };
        let result = Self {
            parent,
            directory,
            name,
            layout,
            removed: false,
        };
        let marker = layout.marker(result.name.as_bytes());
        sys::cvt(unsafe {
            libc::fsetxattr(
                result.directory.as_raw_fd(),
                MARKER.as_ptr().cast(),
                marker.as_ptr().cast(),
                marker.len(),
                0,
            )
        })
        .map_err(|error| {
            if error.raw_os_error() == Some(libc::ENOTSUP) {
                unsupported_filesystem()
            } else {
                error
            }
        })?;
        // Persist the marker; the scratch name need not survive. Commit syncs publication.
        sys::sync(result.directory.as_raw_fd())?;
        Ok(result)
    }
    pub fn entry(&self) -> CString {
        self.layout.slot(0)
    }
    pub(crate) fn slot(&self, index: usize) -> CString {
        self.layout.slot(index)
    }
    pub(crate) fn open_file(&self, slot: &CStr) -> io::Result<std::fs::File> {
        let fd = sys::cvt(unsafe {
            libc::openat(
                self.directory.as_raw_fd(),
                slot.as_ptr(),
                libc::O_RDWR | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC | libc::O_NOFOLLOW,
                0o600,
            )
        })?;
        Ok(unsafe { std::fs::File::from_raw_fd(fd) })
    }
    pub fn commit(&self, name: &CString, flags: u32) -> io::Result<()> {
        self.publish(name, flags)?;
        sys::sync(self.parent.as_raw_fd())
    }
    pub(crate) fn publish(&self, name: &CString, flags: u32) -> io::Result<()> {
        self.publish_slot(&self.entry(), name, flags)
    }
    pub(crate) fn publish_slot(&self, slot: &CStr, name: &CStr, flags: u32) -> io::Result<()> {
        sys::cvt(unsafe {
            libc::renameat2(
                self.directory.as_raw_fd(),
                slot.as_ptr(),
                self.parent.as_raw_fd(),
                name.as_ptr(),
                flags,
            )
        })
        .map(|_| ())
    }
    pub(crate) fn remove_empty(&mut self) -> io::Result<()> {
        if self.removed {
            return Ok(());
        }
        let current = sys::stat_at(self.parent.as_raw_fd(), self.name.as_bytes())?;
        let held = sys::stat(self.directory.as_raw_fd())?;
        if (current.st_dev, current.st_ino) != (held.st_dev, held.st_ino) {
            return Err(firemage_mount_sync::changed(
                "staging directory changed during cleanup",
            ));
        }
        sys::cvt(unsafe {
            libc::unlinkat(
                self.parent.as_raw_fd(),
                self.name.as_ptr(),
                libc::AT_REMOVEDIR,
            )
        })?;
        self.removed = true;
        Ok(())
    }
}
fn ensure_created(created: &libc::stat, current: &libc::stat) -> io::Result<()> {
    if (created.st_dev, created.st_ino) != (current.st_dev, current.st_ino)
        || current.st_mode & libc::S_IFMT != libc::S_IFDIR
        || current.st_uid != unsafe { libc::geteuid() }
    {
        return Err(firemage_mount_sync::changed(
            "staging directory changed during creation",
        ));
    }
    Ok(())
}
pub(crate) fn is_descriptor_pressure(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(libc::EMFILE | libc::ENFILE))
}
pub(crate) fn unsupported_filesystem() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "mount destination filesystem requires user extended attributes for safe staging; choose a filesystem with user xattr support",
    )
}
impl Drop for Staging {
    fn drop(&mut self) {
        if !self.removed && matches!(self.layout, Layout::Single) {
            unsafe {
                libc::unlinkat(self.directory.as_raw_fd(), self.entry().as_ptr(), 0);
            }
        }
        let _ = self.remove_empty();
    }
}

#[cfg(test)]
#[path = "tests/staging_tests.rs"]
mod tests;
