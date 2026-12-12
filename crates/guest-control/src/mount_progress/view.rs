use firemage_mount_types::{MAX_PUBLIC_MOUNT_STATUS_BYTES, VmMountStatus};
use std::{
    io,
    sync::{Arc, RwLock},
};

pub(super) struct Snapshot {
    pub(super) status: VmMountStatus,
    pub(super) bytes: Vec<u8>,
}

/// Readers never take a control, registry or file-transfer lock.
pub(crate) struct ProgressView(RwLock<Arc<Snapshot>>);

impl ProgressView {
    pub(crate) fn new() -> io::Result<Arc<Self>> {
        let status = VmMountStatus::default();
        let bytes = serde_json::to_vec(&status).map_err(io::Error::other)?;
        Ok(Arc::new(Self(RwLock::new(Arc::new(Snapshot {
            status,
            bytes,
        })))))
    }

    // Callers publish only after the corresponding run or binding state is committed.
    pub(crate) fn publish(&self, status: VmMountStatus) -> io::Result<()> {
        status.ensure_valid().map_err(io::Error::other)?;
        let bytes = serde_json::to_vec(&status).map_err(io::Error::other)?;
        if bytes.len() + 4 > MAX_PUBLIC_MOUNT_STATUS_BYTES {
            return Err(io::Error::other("mount status exceeds public reply limit"));
        }
        *self
            .0
            .write()
            .map_err(|_| io::Error::other("mount progress lock failed"))? =
            Arc::new(Snapshot { status, bytes });
        Ok(())
    }

    pub(super) fn snapshot(&self) -> io::Result<Arc<Snapshot>> {
        self.0
            .read()
            .map(|snapshot| snapshot.clone())
            .map_err(|_| io::Error::other("mount progress lock failed"))
    }

    pub(crate) fn status(&self) -> io::Result<VmMountStatus> {
        Ok(self.snapshot()?.status.clone())
    }
}
