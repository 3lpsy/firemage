use anyhow::{Result, ensure};
use std::{
    os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
    path::Path,
    sync::Arc,
};

/// Keep the filesystem inode alive so unlink/rebind cannot reuse the watched socket identity.
#[derive(Clone)]
pub(super) struct SocketIdentity {
    _file: Arc<std::fs::File>,
    device: u64,
    inode: u64,
}
impl SocketIdentity {
    pub fn capture(path: &Path) -> Result<Self> {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path)?;
        let metadata = file.metadata()?;
        ensure!(
            metadata.file_type().is_socket(),
            "usbmuxd endpoint is not a filesystem socket"
        );
        Ok(Self {
            _file: Arc::new(file),
            device: metadata.dev(),
            inode: metadata.ino(),
        })
    }
    pub fn is_current(&self, path: &Path) -> bool {
        std::fs::symlink_metadata(path).is_ok_and(|metadata| {
            metadata.file_type().is_socket()
                && metadata.dev() == self.device
                && metadata.ino() == self.inode
        })
    }
}
