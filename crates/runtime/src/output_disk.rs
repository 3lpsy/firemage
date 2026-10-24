use crate::Runtime;
use firemage_wire::{ExtractionIsolation, IsolationMode};
use std::{
    fs::File,
    os::{
        fd::AsRawFd,
        unix::fs::{OpenOptionsExt, PermissionsExt},
    },
    path::Path,
};

impl Runtime {
    /// The host's extraction level; anything below `full` is logged on every read.
    pub(crate) fn extraction_isolation(&self, vm: &str) -> ExtractionIsolation {
        let level = self.config.extraction_isolation();
        if !level.is_full() {
            tracing::warn!(vm, %level, "guest disk read with reduced extraction isolation");
        }
        level
    }

    /// One guest file from a stopped disk, reclaiming a jailed disk's ownership first.
    pub(crate) async fn extract_output(
        &self,
        vm: &str,
        mode: IsolationMode,
        disk: &Path,
        guest_path: &str,
        destination: &Path,
    ) -> anyhow::Result<()> {
        let bytes = self.read_output(vm, mode, disk, guest_path).await?;
        tokio::fs::write(destination, bytes).await?;
        Ok(())
    }

    /// Bounded path downloads stay in memory, so caller cancellation leaves no named file.
    pub(crate) async fn read_output(
        &self,
        vm: &str,
        mode: IsolationMode,
        disk: &Path,
        guest_path: &str,
    ) -> anyhow::Result<Vec<u8>> {
        let _claimed = (mode == IsolationMode::Jailed)
            .then(|| claim_stopped_disk(disk))
            .transpose()?;
        firemage_assets::extract_bytes(disk, guest_path, self.extraction_isolation(vm)).await
    }
}

// Called under the VM lock after stop; the next jailed start reassigns the disk UID.
pub(crate) fn claim_stopped_disk(path: &Path) -> anyhow::Result<File> {
    anyhow::ensure!(
        unsafe { libc::geteuid() } == 0,
        "jailed output extraction requires the root host service"
    );
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    anyhow::ensure!(
        file.metadata()?.is_file(),
        "guest output disk must be a regular file"
    );
    anyhow::ensure!(
        unsafe { libc::fchown(file.as_raw_fd(), 0, 0) } == 0,
        "cannot reclaim stopped guest disk: {}",
        std::io::Error::last_os_error()
    );
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    Ok(file)
}
