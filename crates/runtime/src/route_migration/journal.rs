use super::RouteMigrationPlan;
use crate::Runtime;
use sha2::{Digest, Sha256};
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

const JOURNAL: &str = "outbound-migration-v1.json";
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    plan: RouteMigrationPlan,
    config_path: PathBuf,
    config_before: Vec<u8>,
    config_after: Vec<u8>,
}
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn write(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    firemage_config::write_private(path, bytes)?;
    std::fs::File::open(path.parent().unwrap_or_else(|| Path::new(".")))?.sync_all()?;
    Ok(())
}
impl Runtime {
    /// Retain exact input and output bytes before the database transaction can publish routes.
    pub async fn stage_outbound_migration(&self, config_path: &Path) -> anyhow::Result<()> {
        let path = self.config.data_dir().join(JOURNAL);
        firemage_errors::ensure_state!(
            !path.exists(),
            "outbound migration journal exists; resume it"
        );
        let config_path = std::fs::canonicalize(config_path)?;
        let config_before = std::fs::read(&config_path)?;
        let mut configuration: toml::Value =
            firemage_redact::from_toml(std::str::from_utf8(&config_before)?)?;
        let plan = self.plan_outbound_migration().await?;
        configuration
            .as_table_mut()
            .ok_or_else(|| anyhow::anyhow!("configuration must be a TOML table"))?
            .insert(
                "server".into(),
                toml::Value::try_from(&plan.effective_after)?,
            );
        let config_after = toml::to_string_pretty(&configuration)?.into_bytes();
        let journal = Journal {
            plan,
            config_path,
            config_before,
            config_after,
        };
        let bytes = serde_json::to_vec(&journal)?;
        anyhow::ensure!(
            bytes.len() <= 64 * 1024 * 1024,
            "migration journal exceeds 64 MiB; migrate a smaller catalog"
        );
        write(&path, &bytes)
    }
    /// Resume after either database or configuration publication without choosing new proxy IDs.
    pub async fn resume_outbound_migration(&self, config_path: &Path) -> anyhow::Result<()> {
        let path = self.config.data_dir().join(JOURNAL);
        let journal = read(&path)?;
        anyhow::ensure!(
            std::fs::canonicalize(config_path)? == journal.config_path,
            "migration configuration path changed"
        );
        let current = std::fs::read(&journal.config_path)?;
        anyhow::ensure!(
            current == journal.config_before || current == journal.config_after,
            "configuration changed since migration planning"
        );
        let bytes = std::fs::read(&path)?;
        let journal_digest = digest(&bytes);
        let config_digest = digest(&journal.config_after);
        if firemage_queries::outbound_migration(&self.db)
            .await?
            .is_none()
        {
            anyhow::ensure!(
                serde_json::to_value(&self.config)?
                    == serde_json::to_value(&journal.plan.effective_before)?,
                "effective configuration overrides changed since migration planning"
            );
        }
        firemage_queries::apply_route_migration(
            &self.db,
            &journal.plan.changes,
            &journal_digest,
            &config_digest,
        )
        .await?;
        if current != journal.config_after {
            write(&journal.config_path, &journal.config_after)?;
        }
        firemage_queries::complete_route_migration(&self.db, &journal_digest, &config_digest).await
    }
    /// Apply the migration's archived policy view without modifying snapshot bytes or metadata.
    pub(crate) async fn apply_snapshot_route_migration(
        &self,
        owner: &str,
        id: &str,
        manifest: &mut firemage_wire::SnapshotManifest,
    ) -> anyhow::Result<()> {
        let Some(policy) = &manifest.spec.egress else {
            return Ok(());
        };
        if self.ensure_explicit_policy_routes(policy).is_ok() {
            return Ok(());
        }
        self.ensure_outbound_migration_ready().await?;
        let path = self.config.data_dir().join(JOURNAL);
        firemage_errors::ensure_state!(
            path.exists(),
            "snapshot inherited a legacy route with no migration input; migrate it on its source host before restore"
        );
        let journal = read(&path)?;
        let planned = journal.plan.changes.snapshots.iter().find(|snapshot| snapshot.id == id && snapshot.owner == owner)
            .ok_or_else(|| firemage_errors::conflict!("snapshot has no recorded legacy route; uploaded inherited routes require explicit source-host migration input"))?;
        let row = firemage_queries::snapshot(&self.db, owner, id).await?;
        firemage_errors::ensure_state!(
            row.sha256 == planned.sha256 && row.manifest == planned.manifest,
            "snapshot identity changed since route migration"
        );
        let original: firemage_wire::SnapshotManifest = serde_json::from_str(&planned.manifest)?;
        firemage_errors::ensure_state!(
            serde_json::to_value(&original)? == serde_json::to_value(&*manifest)?,
            "snapshot manifest differs from migration input"
        );
        self.validate_policy_references(owner, &planned.policy)
            .await?;
        self.ensure_explicit_policy_routes(&planned.policy)?;
        manifest.spec.egress = Some(planned.policy.clone());
        Ok(())
    }
    /// Startup checks this before recovering VMs or creating any background workers.
    pub async fn ensure_outbound_migration_ready(&self) -> anyhow::Result<()> {
        let path = self.config.data_dir().join(JOURNAL);
        let marker = firemage_queries::outbound_migration(&self.db).await?;
        match (path.exists(), marker) {
            (false, None) => Ok(()),
            (true, Some(marker)) => {
                let _journal = read(&path)?;
                anyhow::ensure!(
                    marker.completed
                        && marker.version == 1
                        && marker.journal_digest == digest(&std::fs::read(&path)?),
                    "outbound migration is incomplete; resume migration before startup"
                );
                anyhow::ensure!(
                    self.config.outbound_configuration_version == Some(1),
                    "effective configuration differs from migrated configuration; remove legacy overrides or resume migration"
                );
                Ok(())
            }
            _ => anyhow::bail!(
                "outbound migration journal and database disagree; restore backup or resume migration"
            ),
        }
    }
}
fn read(path: &Path) -> anyhow::Result<Journal> {
    let metadata = std::fs::symlink_metadata(path)?;
    anyhow::ensure!(
        metadata.is_file()
            && metadata.permissions().mode() & 0o077 == 0
            && metadata.len() <= 64 * 1024 * 1024,
        "migration journal must be a private regular file no larger than 64 MiB"
    );
    let journal: Journal = serde_json::from_slice(&std::fs::read(path)?)?;
    anyhow::ensure!(
        journal.plan.version == 1,
        "unsupported outbound migration journal version"
    );
    Ok(journal)
}
