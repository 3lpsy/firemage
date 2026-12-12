use crate::Runtime;
use firemage_wire::{Snapshot, SnapshotUpload};
use std::path::Path;

impl Runtime {
    /// Imports a snapshot archive from a host path: copied into the snapshot directory under
    /// the size limit, then registered like an uploaded one.
    pub async fn import_snapshot_file(
        &self,
        owner: &str,
        input: SnapshotUpload,
        source: &Path,
    ) -> anyhow::Result<Snapshot> {
        firemage_wire::ensure_alias("snapshot alias", &input.alias)?;
        let limit = self.config.snapshot_max_bytes();
        let metadata = tokio::fs::metadata(source).await?;
        firemage_errors::ensure_valid!(
            metadata.is_file(),
            "snapshot source must be a regular file"
        );
        firemage_errors::ensure_valid!(
            metadata.len() <= limit,
            "snapshot exceeds configured upload limit"
        );
        let temporary = tempfile::Builder::new()
            .prefix("import-")
            .tempfile_in(self.snapshot_directory()?)?;
        tokio::fs::copy(source, temporary.path()).await?;
        self.import_snapshot(owner, input, temporary.path()).await
    }
}
