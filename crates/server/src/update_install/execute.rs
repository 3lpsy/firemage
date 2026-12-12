use super::controller::Install;
use firemage_engine::{Engine, UpdateJournal, UpdatePhase};
use std::os::unix::fs::PermissionsExt;

impl Install {
    /// Called after connections, refresh and workers have drained, with engine lock retained.
    pub(crate) async fn execute(self, engine: &Engine) -> anyhow::Result<()> {
        let config = engine.config();
        let mut journal = UpdateJournal::read(&config.data_dir())?
            .ok_or_else(|| anyhow::anyhow!("accepted update journal is missing"))?;
        let backup_directory = tempfile::Builder::new()
            .prefix("update-recovery-")
            .tempdir_in(config.data_dir())?
            .keep();
        std::fs::File::open(config.data_dir())?.sync_all()?;
        let backup = backup_directory.join("database.sqlite");
        journal.backup = backup.clone();
        journal.message = "Server drained; preparing recovery backup".into();
        journal.save(&config.data_dir())?;
        firemage_queries::backup_before_outbound_migration(&config.database(), &backup).await?;
        firemage_config::write_private(
            &backup_directory.join("config.toml"),
            toml::to_string(config)?.as_bytes(),
        )?;
        std::fs::File::open(&backup_directory)?.sync_all()?;
        let probe = backup_directory.join("migration-probe.sqlite");
        std::fs::copy(&backup, &probe)?;
        super::preflight::candidate(&self.staged, &self.version, config, Some(&probe)).await?;
        std::fs::remove_file(&probe)?;
        self.target.ensure_current()?;
        let previous = self.target.previous()?;
        journal.previous = previous;
        journal.phase = UpdatePhase::Prepared;
        journal.message = "Verified update prepared; original database backup retained".into();
        journal.save(&config.data_dir())?;
        self.replace_and_restart(engine, journal).await
    }
    async fn replace_and_restart(
        &self,
        engine: &Engine,
        mut journal: UpdateJournal,
    ) -> anyhow::Result<()> {
        let config = engine.config();
        let lock = engine.update_lock()?;
        // Closing a pool affects every clone, after all operation and connection drain. The
        // writer closes last, so its final close checkpoints a WAL into the database file.
        engine.runtime.reads.clone().close().await?;
        engine.runtime.db.clone().close().await?;
        std::fs::set_permissions(
            &self.staged,
            std::fs::Permissions::from_mode(self.target.mode),
        )?;
        std::fs::File::open(&self.staged)?.sync_all()?;
        if let Err(error) = self.target.replace(&self.staged) {
            return self.rollback(engine, journal, error);
        }
        journal.phase = UpdatePhase::Replaced;
        journal.message = "Verified binary installed; restarting".into();
        if let Err(error) = journal.save(&config.data_dir()) {
            return self.rollback(engine, journal, error);
        }
        let error = super::restart::execute(&self.target.path, &lock);
        self.rollback(engine, journal, error)
    }
    fn rollback(
        &self,
        engine: &Engine,
        mut journal: UpdateJournal,
        error: anyhow::Error,
    ) -> anyhow::Result<()> {
        // No new process ran, so the original executable still matches the live database.
        if let Err(restore) = self.target.replace(&journal.previous) {
            journal.phase = UpdatePhase::Replaced;
            journal.message = format!(
                "Update replacement failed and restoring the original executable failed: {restore}; original error: {error}"
            );
            journal.save(&engine.config().data_dir())?;
            anyhow::bail!(journal.message);
        }
        journal.phase = UpdatePhase::Failed;
        journal.message = format!("Update restart failed; original executable restored: {error}");
        journal.save(&engine.config().data_dir())?;
        Err(anyhow::anyhow!(journal.message))
    }
}

#[cfg(test)]
mod tests;
