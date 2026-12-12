use super::restore_files::DiskSwap;
use crate::Runtime;
use anyhow::Context;
use firemage_vm_log_layer::vm_span;
use std::{
    path::Path,
    time::{Duration, SystemTime},
};

// A configured snapshot directory may be shared, so only long-idle temps are someone's crash.
const LIBRARY_TEMP_AGE: Duration = Duration::from_secs(3600);

impl Runtime {
    // A failed restore can leave a live VMM on uncommitted disks; no new writes may start.
    pub(crate) fn ensure_no_pending_restore(&self, id: &str) -> anyhow::Result<()> {
        let directory = self.directory(id);
        let work = entries(&directory)?;
        firemage_errors::ensure_state!(
            !work
                .iter()
                .any(|(name, _)| name.starts_with("restore-backup-")),
            "VM has an incomplete snapshot restore; Stop the VM and restart the server to recover its disks"
        );
        if work
            .iter()
            .any(|(name, _)| name.starts_with("restore-committed-"))
        {
            self.sync_snapshot_commit(&directory)?;
        }
        Ok(())
    }

    // A prior commit may have renamed its backup but failed to sync the directory.
    fn sync_snapshot_commit(&self, directory: &Path) -> anyhow::Result<()> {
        let file = std::fs::File::open(directory)?;
        #[cfg(test)]
        if self
            .snapshot_commit_sync_failure
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            return Err(std::io::Error::from_raw_os_error(libc::EIO).into());
        }
        file.sync_all()
            .context("persisting snapshot restore commit")
    }

    /// Startup pass over work a crash interrupted: rolls back stopped restore disk swaps,
    /// and removes restore stages and stale library capture, import and upload temps.
    pub async fn recover_snapshot_work(&self) -> anyhow::Result<()> {
        let rows = firemage_queries::vms(&self.db, None).await?;
        for row in &rows {
            let _span = vm_span!(row.id, Snapshot).entered();
            let directory = self.directory(&row.id);
            let work = entries(&directory)?;
            if work
                .iter()
                .any(|(name, path)| name.starts_with("restore-committed-") && path.is_dir())
            {
                // Persist the commit name before cleanup can remove its admission marker.
                self.sync_snapshot_commit(&directory)?;
            }
            for (name, path) in work {
                if (name.starts_with("restore-stage-") || name.starts_with("restore-committed-"))
                    && path.is_dir()
                {
                    std::fs::remove_dir_all(&path)?;
                } else if name.starts_with("restore-backup-") && path.is_dir() {
                    let is_live = row
                        .pid
                        .zip(row.process_start.as_deref())
                        .is_some_and(|(pid, start)| firemage_runtime_process::is_alive(pid, start));
                    if !is_live {
                        DiskSwap::recover(&directory, &path)?;
                    } else {
                        // State observation cannot prove that restore validation and commit finished.
                        continue;
                    }
                } else {
                    continue;
                }
                tracing::info!(vm = row.id, path = %path.display(), "recovered interrupted snapshot restore");
            }
        }
        let library = self.config.snapshot_dir();
        for (name, path) in entries(&library)? {
            let is_temp = ["capture-", "import-", "upload-"]
                .iter()
                .any(|prefix| name.starts_with(prefix));
            if is_temp && is_idle(&path)? {
                if path.is_dir() {
                    std::fs::remove_dir_all(&path)?;
                } else {
                    std::fs::remove_file(&path)?;
                }
                tracing::info!(path = %path.display(), "removed stale snapshot temp");
            }
        }
        Ok(())
    }
}

/// Entries of `directory` that are not symlinks; none when it does not exist.
fn entries(directory: &Path) -> anyhow::Result<Vec<(String, std::path::PathBuf)>> {
    let mut found = Vec::new();
    let iterator = match std::fs::read_dir(directory) {
        Ok(iterator) => iterator,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(found),
        Err(error) => return Err(error.into()),
    };
    for entry in iterator {
        let entry = entry?;
        if let Ok(name) = entry.file_name().into_string()
            && !entry.file_type()?.is_symlink()
        {
            found.push((name, entry.path()));
        }
    }
    Ok(found)
}

// Neither the entry nor, for a directory, any direct child changed within LIBRARY_TEMP_AGE.
fn is_idle(path: &Path) -> anyhow::Result<bool> {
    let cutoff = SystemTime::now() - LIBRARY_TEMP_AGE;
    let mut newest = std::fs::symlink_metadata(path)?.modified()?;
    if path.is_dir() {
        for (_, child) in entries(path)? {
            newest = newest.max(std::fs::symlink_metadata(child)?.modified()?);
        }
    }
    Ok(newest < cutoff)
}
