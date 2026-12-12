use crate::Runtime;
use firemage_wire::{GuestDirectory, ensure_guest_inode};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

impl Runtime {
    /// Lists one directory of a stopped Persistent disk or a Job run's disk (`None` = latest).
    pub async fn guest_directory(
        &self,
        owner: &str,
        id: &str,
        inode: u32,
        run: Option<&str>,
    ) -> anyhow::Result<GuestDirectory> {
        let _guard = self.lock(id).await;
        let (_disk, path) = self.guest_disk(owner, id, inode, run).await?;
        let entries = firemage_assets::guest_directory(&path, inode, self.extraction_isolation(id))
            .await
            .inspect_err(|error| {
                crate::output_disk::log_reader_failure(id, "guest directory read failed", error)
            })?;
        tracing::debug!(
            vm = id,
            inode,
            run,
            entries = entries.len(),
            "guest directory listed"
        );
        Ok(GuestDirectory {
            inode,
            entries,
            max_file_bytes: self.config.asset_max_bytes(),
        })
    }

    pub async fn guest_download(
        &self,
        owner: &str,
        id: &str,
        inode: u32,
        run: Option<&str>,
    ) -> anyhow::Result<(tokio::fs::File, u64)> {
        let _guard = self.lock(id).await;
        let (_disk, path) = self.guest_disk(owner, id, inode, run).await?;
        let mut file = tokio::fs::File::from_std(tempfile::tempfile_in(self.directory(id))?);
        let size = firemage_assets::guest_download(
            &path,
            inode,
            &mut file,
            self.config.asset_max_bytes(),
            self.extraction_isolation(id),
        )
        .await
        .inspect_err(|error| {
            crate::output_disk::log_reader_failure(id, "guest file download failed", error)
        })?;
        file.flush().await?;
        file.rewind().await?;
        tracing::info!(vm = id, inode, run, bytes = size, "guest file downloaded");
        Ok((file, size))
    }

    /// Opens the readable root disk, reclaiming a jailed disk's ownership first.
    async fn guest_disk(
        &self,
        owner: &str,
        id: &str,
        inode: u32,
        run: Option<&str>,
    ) -> anyhow::Result<(std::fs::File, std::path::PathBuf)> {
        ensure_guest_inode(inode)?;
        let (spec, path) = self.readable_disk(owner, id, run, "guest browsing").await?;
        let file = if spec.security.mode == firemage_wire::IsolationMode::Jailed {
            crate::output_disk::claim_stopped_disk(&path)?
        } else {
            use std::os::unix::fs::OpenOptionsExt;
            let file = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(&path)?;
            anyhow::ensure!(
                file.metadata()?.is_file(),
                "guest disk must be a regular file"
            );
            file
        };
        Ok((file, path))
    }
}

#[cfg(test)]
mod tests;
