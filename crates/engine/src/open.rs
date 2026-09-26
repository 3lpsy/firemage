use firemage_config::Server;
use firemage_runtime::Runtime;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

/// One opened data directory: the runtime plus the exclusive `server.lock` that keeps a
/// second `serve` or `direct` process off the same directory. Dropping it releases the lock.
pub struct Engine {
    pub runtime: Runtime,
    _lock: std::fs::File,
}

impl Engine {
    /// The `serve` startup sequence: rustls provider, validated config, canonical 0700 data
    /// dir, `server.lock`, database connection and migrations, egress catalog migration.
    pub async fn open(mut config: Server) -> anyhow::Result<Self> {
        let _ = rustls::crypto::ring::default_provider().install_default();
        config.validate()?;
        tokio::fs::create_dir_all(config.data_dir()).await?;
        config.data_dir = Some(tokio::fs::canonicalize(config.data_dir()).await?);
        tokio::fs::set_permissions(config.data_dir(), std::fs::Permissions::from_mode(0o700))
            .await?;
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(config.data_dir().join("server.lock"))?;
        lock.try_lock().map_err(|_| {
            anyhow::anyhow!("another Firemage process is using this data directory")
        })?;
        let db = firemage_queries::connect(&config.database()).await?;
        let runtime = Runtime::new(db, config);
        runtime.migrate_egress_catalog().await?;
        Ok(Self {
            runtime,
            _lock: lock,
        })
    }
    /// Effective configuration with the canonical data directory.
    pub fn config(&self) -> &Server {
        &self.runtime.config
    }
}
