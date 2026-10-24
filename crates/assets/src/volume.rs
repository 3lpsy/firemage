use anyhow::Context;
use std::{os::unix::fs::PermissionsExt, path::Path};

/// Creates an empty sparse ext4 volume labeled `label`, root-owned inside, 0600 on the host.
/// Builds `<destination>.partial` and renames it, so a failure never leaves a usable disk.
pub async fn volume(destination: &Path, size_mib: u64, label: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        !label.is_empty() && label.len() <= 16,
        "volume label must be 1-16 bytes"
    );
    let partial = destination.with_extension("partial");
    let result = async {
        let file = tokio::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&partial)
            .await?;
        file.set_len(
            size_mib
                .checked_mul(1024 * 1024)
                .context("volume too large")?,
        )
        .await?;
        drop(file);
        crate::command(
            "mkfs.ext4",
            &[
                "-q",
                "-F",
                "-L",
                label,
                "-m",
                "0",
                "-E",
                "root_owner=0:0,lazy_itable_init=1,lazy_journal_init=1",
                partial.to_str().context("non-UTF8 volume path")?,
            ],
        )
        .await?;
        tokio::fs::set_permissions(&partial, std::fs::Permissions::from_mode(0o600)).await?;
        tokio::fs::rename(&partial, destination).await?;
        anyhow::Ok(())
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(&partial).await;
    }
    result
}

#[cfg(test)]
#[path = "tests/volume_tests.rs"]
mod tests;
