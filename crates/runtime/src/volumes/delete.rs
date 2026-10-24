use crate::Runtime;

impl Runtime {
    /// Deletes a stopped VM's volume disk; the definition stays, so the next start creates it
    /// empty. This is also the reset.
    pub async fn delete_volume(&self, owner: &str, id: &str, name: &str) -> anyhow::Result<()> {
        // The name joins a host path, so it is validated first.
        firemage_wire::ensure_volume_name(name)?;
        let _vm = self.lock(id).await;
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        self.ensure_no_pending_restore(id)?;
        anyhow::ensure!(
            matches!(row.state.as_str(), "defined" | "stopped" | "failed")
                && !self.children.lock().await.contains_key(id),
            "stop the VM before deleting a volume"
        );
        let file = firemage_wire::volume_file(name);
        let path = self.directory(id).join(&file);
        let metadata = match tokio::fs::symlink_metadata(&path).await {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                anyhow::bail!("volume {name} has no disk")
            }
            Err(error) => return Err(error.into()),
        };
        anyhow::ensure!(metadata.is_file(), "volume {name} is not a regular file");
        self.invalidate_raw_snapshots(id)?;
        tokio::fs::remove_file(&path).await?;
        let link = self.jail_root(&row).join("resources").join(&file);
        match tokio::fs::remove_file(link).await {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }
}
