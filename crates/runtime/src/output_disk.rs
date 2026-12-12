#![allow(unsafe_code)]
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
        let result = async {
            let _claimed = (mode == IsolationMode::Jailed)
                .then(|| claim_stopped_disk(disk))
                .transpose()?;
            firemage_assets::extract_bytes(disk, guest_path, self.extraction_isolation(vm)).await
        }
        .await;
        let disk = disk.file_name().unwrap_or_default().to_string_lossy();
        match &result {
            Ok(bytes) => tracing::debug!(
                vm,
                log_source = "disk",
                %disk,
                path = guest_path,
                bytes = bytes.len(),
                "guest file read from a stopped disk"
            ),
            Err(error) => {
                log_reader_failure(vm, "guest file read from a stopped disk failed", error)
            }
        }
        result
    }
}

/// A guest disk read's failure in the VM's log: ERROR when the host's reader (debugfs, its
/// sandbox) failed, WARN when debugfs reported the guest's own disk or path as the cause.
pub(crate) fn log_reader_failure(vm: &str, message: &str, error: &anyhow::Error) {
    let error_text = format!("{error:#}");
    if firemage_errors::Expected::kind_of(error).is_none() {
        tracing::error!(vm, log_source = "disk", error = %error_text, "{message}");
    } else {
        tracing::warn!(vm, log_source = "disk", error = %error_text, "{message}");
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
