use crate::FilesystemEndpoint;
use std::{
    io,
    os::{
        fd::OwnedFd,
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
        },
    },
    path::{Path, PathBuf},
};

pub(crate) fn open(root: &Path) -> io::Result<(OwnedFd, PathBuf)> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(root)?;
    let canonical = std::fs::canonicalize(root)?;
    let named = std::fs::metadata(&canonical)?;
    let held = file.metadata()?;
    if (named.dev(), named.ino()) != (held.dev(), held.ino()) {
        return Err(firemage_mount_sync::changed(
            "mount root changed while opening",
        ));
    }
    Ok((file.into(), canonical))
}

impl FilesystemEndpoint {
    /// The caller binds this authorized spelling to the pinned root, never to an ambient lookup.
    pub fn with_link_root(mut self, root: &Path) -> io::Result<Self> {
        self.link_root = Some(
            firemage_mount_types::LinkRoot::new(root.as_os_str().as_bytes())
                .map_err(io::Error::other)?,
        );
        Ok(self)
    }
}
