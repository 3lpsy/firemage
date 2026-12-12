use firemage_config::Server;
use firemage_runtime::Runtime;
use std::{
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
};

/// Offline migration holds the same exclusive lock as serve/direct and starts no workers.
pub struct OutboundMigration {
    runtime: Runtime,
    _lock: std::sync::Arc<firemage_runtime_host::DataDirectoryLock>,
    _scratch: Option<tempfile::TempDir>,
}
impl OutboundMigration {
    pub async fn open(
        mut config: Server,
        config_path: &Path,
        dry_run: bool,
    ) -> anyhow::Result<Self> {
        config.validate()?;
        config.data_dir = Some(std::fs::canonicalize(config.data_dir())?);
        let data_dir = config.data_dir();
        std::fs::set_permissions(&data_dir, std::fs::Permissions::from_mode(0o700))?;
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(data_dir.join("server.lock"))?;
        lock.try_lock()
            .map_err(|_| anyhow::anyhow!("stop serve/direct before migrating outbound routes"))?;
        let lock = firemage_runtime_host::DataDirectoryLock::new(lock);
        let scratch = if dry_run {
            Some(tempfile::tempdir_in(&data_dir)?)
        } else {
            None
        };
        let backup_dir = scratch
            .as_ref()
            .map(|dir| dir.path().to_owned())
            .unwrap_or_else(|| data_dir.join("outbound-migration-backup"));
        std::fs::create_dir_all(&backup_dir)?;
        let metadata = std::fs::symlink_metadata(&backup_dir)?;
        anyhow::ensure!(
            metadata.is_dir(),
            "migration backup path must be a directory"
        );
        std::fs::set_permissions(&backup_dir, std::fs::Permissions::from_mode(0o700))?;
        let backup_db = backup_dir.join("firemage.db");
        let ready = backup_dir.join("complete");
        anyhow::ensure!(
            !backup_db.exists() || ready.is_file(),
            "migration backup is incomplete; preserve it and move the backup directory before retrying"
        );
        if !backup_db.exists() {
            let config_bytes = std::fs::read(config_path)?;
            firemage_config::write_private(&backup_dir.join("config.toml"), &config_bytes)?;
            firemage_queries::backup_before_outbound_migration(&config.database(), &backup_db)
                .await?;
            firemage_config::write_private(&ready, b"1\n")?;
            std::fs::File::open(&backup_dir)?.sync_all()?;
        }
        let database = if dry_run {
            format!("sqlite://{}?mode=rw", backup_db.display())
        } else {
            config.database()
        };
        let db = firemage_queries::connect(&database).await?;
        Ok(Self {
            runtime: Runtime::new(db, config),
            _lock: lock,
            _scratch: scratch,
        })
    }
    /// Dry-run output lists redacted route changes; journal contents remain private.
    pub async fn summary(&self) -> anyhow::Result<String> {
        let plan = self.runtime.plan_outbound_migration().await?;
        plan.redacted_summary()
    }
    pub async fn apply(&self, config_path: &Path) -> anyhow::Result<()> {
        anyhow::ensure!(self._scratch.is_none(), "cannot apply a dry-run migration");
        if !self
            .runtime
            .config
            .data_dir()
            .join("outbound-migration-v1.json")
            .exists()
        {
            self.runtime.stage_outbound_migration(config_path).await?;
        }
        self.runtime.resume_outbound_migration(config_path).await
    }
}

#[cfg(test)]
mod tests;
