use anyhow::Context;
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
    ensure_guest_path(guest_path)?;
    let mut sandbox = crate::extract_sandbox::command(disk, guest_path, isolation)
        .await
        .with_context(|| prerequisites(isolation))?;
    extract_with(&mut sandbox.command, guest_path, output).await
}

/// What a failed setup means: the sandboxed levels need host tools, `none` only the disk.
pub(crate) fn prerequisites(isolation: ExtractionIsolation) -> &'static str {
    if isolation == ExtractionIsolation::None {
        "cannot open the guest disk"
    } else {
        "cannot prepare isolated extraction; install bubblewrap and e2fsprogs and enable user namespaces"
    }
}

/// One `cat` of `guest_path`, bounded like every other guest read, written to `output`.
async fn extract_with(
    command: &mut Command,
    guest_path: &str,
    output: &Path,
) -> anyhow::Result<()> {
    let mut bytes = Vec::new();
    crate::guest_files::run_reader(
        command,
        &mut bytes,
        64 * 1024 * 1024,
        crate::guest_files::READ_BUDGET,
    )
    .await
    .with_context(|| format!("reading /{guest_path}"))?;
    let mut file = tokio::fs::File::create(output).await?;
    file.write_all(&bytes).await?;
    file.flush().await?;
    Ok(())
}
