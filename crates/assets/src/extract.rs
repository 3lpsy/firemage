use firemage_wire::{ExtractionIsolation, ensure_guest_path};
use std::path::Path;
use tokio::{io::AsyncWriteExt, process::Command};

/// Reads one guest file from a stopped disk at the host's extraction level.
pub async fn extract(
    disk: &Path,
    guest_path: &str,
    output: &Path,
    isolation: ExtractionIsolation,
) -> anyhow::Result<()> {
    let bytes = extract_bytes(disk, guest_path, isolation).await?;
    let mut file = tokio::fs::File::create(output).await?;
    file.write_all(&bytes).await?;
    file.flush().await?;
    Ok(())
}

/// Returns bounded guest bytes without creating a host output file.
pub async fn extract_bytes(
    disk: &Path,
    guest_path: &str,
    isolation: ExtractionIsolation,
) -> anyhow::Result<Vec<u8>> {
    ensure_guest_path(guest_path)?;
    let mut sandbox = crate::extract_sandbox::command(disk, guest_path, isolation)
        .await
        .map_err(|error| crate::guest_files::reader_failed(error, prerequisites(isolation)))?;
    extract_with(&mut sandbox.command, guest_path).await
}

/// What a failed setup means: the sandboxed levels need host tools, `none` only the disk.
pub(crate) fn prerequisites(isolation: ExtractionIsolation) -> &'static str {
    if isolation == ExtractionIsolation::None {
        "cannot open the guest disk"
    } else {
        "cannot prepare isolated extraction; install bubblewrap and e2fsprogs and enable user namespaces"
    }
}

/// One `cat` of `guest_path`, bounded like every other guest read.
async fn extract_with(command: &mut Command, guest_path: &str) -> anyhow::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    crate::guest_files::run_reader(
        command,
        &mut bytes,
        64 * 1024 * 1024,
        crate::guest_files::READ_BUDGET,
    )
    .await
    .map_err(|error| crate::guest_files::reader_failed(error, &format!("reading /{guest_path}")))?;
    Ok(bytes)
}

#[cfg(test)]
mod tests;
