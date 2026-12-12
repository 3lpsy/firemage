use firemage_errors::ExpectedContext;
use firemage_wire::VmSpec;
use std::path::Path;
use tokio::io::AsyncReadExt;

/// Largest state file a snapshot bundle accepts; Firecracker writes far less.
const STATE_LIMIT: u64 = 64 * 1024 * 1024;

/// Byte bounds for a VM's snapshot state and memory files: a compromised VMM cannot grow
/// them past what the guest configuration produces.
pub(super) fn snapshot_limits(spec: &VmSpec) -> (u64, u64) {
    (STATE_LIMIT, u64::from(spec.memory_mib) * 1024 * 1024)
}

/// Copies a regular file to a new 0600 file, at most `limit` bytes; a failed copy leaves
/// no destination behind.
pub(super) async fn copy_private(
    source: &Path,
    destination: &Path,
    limit: u64,
) -> anyhow::Result<()> {
    let input = tokio::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(source)
        .await?;
    let metadata = input.metadata().await?;
    firemage_errors::ensure_valid!(metadata.is_file(), "snapshot must be a regular file");
    firemage_errors::ensure_valid!(
        metadata.len() <= limit,
        "snapshot file exceeds {limit} bytes"
    );
    let mut output = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(destination)
        .await
        .expected(
            firemage_errors::Kind::Conflict,
            "snapshot destination must not exist",
        )?;
    let result = async {
        // The source may still grow after the size check.
        let copied = tokio::io::copy(&mut input.take(limit + 1), &mut output).await?;
        firemage_errors::ensure_valid!(copied <= limit, "snapshot file exceeds {limit} bytes");
        output.sync_all().await?;
        anyhow::Ok(())
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(destination).await;
    }
    result
}
