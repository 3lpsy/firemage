use crate::Runtime;

impl Runtime {
    pub(crate) fn egress_pending(&self, id: &str) -> std::path::PathBuf {
        self.config.data_dir().join("egress-pending").join(id)
    }

    pub(crate) fn mark_egress_pending(&self, id: &str) -> anyhow::Result<()> {
        self.mark_egress_pending_as(id, b"")
    }

    /// Replaces the durable marker. A network quarantine records its cause as the content.
    pub(crate) fn mark_egress_pending_as(&self, id: &str, content: &[u8]) -> anyhow::Result<()> {
        use std::io::Write;
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        firemage_wire::ensure_asset_id(id)?;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(self.config.data_dir().join("egress-pending"))?;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(self.egress_pending(id))?;
        file.write_all(content)?;
        file.sync_all()?;
        Ok(())
    }
}
