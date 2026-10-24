use sea_orm::{ConnectOptions, ConnectionTrait, Database, DbBackend, Statement};
use std::{os::unix::fs::PermissionsExt, path::Path};

/// The caller retains the data-directory lock; open without applying schema migrations.
pub async fn backup_before_outbound_migration(url: &str, destination: &Path) -> anyhow::Result<()> {
    anyhow::ensure!(
        url.starts_with("sqlite:") && !url.contains(":memory:"),
        "migration backup requires a persistent SQLite database"
    );
    anyhow::ensure!(
        destination.is_absolute() && !destination.exists(),
        "migration backup destination must be a new absolute path"
    );
    let parent = destination
        .parent()
        .ok_or_else(|| anyhow::anyhow!("backup has no parent"))?;
    let metadata = std::fs::symlink_metadata(parent)?;
    anyhow::ensure!(
        metadata.is_dir() && metadata.permissions().mode() & 0o077 == 0,
        "migration backup directory must be private"
    );
    let destination = destination
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("backup path must be UTF-8"))?;
    let mut options = ConnectOptions::new(url);
    options.max_connections(1).sqlx_logging(false);
    let db = Database::connect(options).await?;
    db.execute(Statement::from_sql_and_values(
        DbBackend::Sqlite,
        "VACUUM INTO ?",
        [destination.into()],
    ))
    .await?;
    db.close().await?;
    std::fs::set_permissions(destination, std::fs::Permissions::from_mode(0o600))?;
    std::fs::File::open(destination)?.sync_all()?;
    std::fs::File::open(parent)?.sync_all()?;
    Ok(())
}
