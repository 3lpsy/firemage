use firemage_config::Server;
use firemage_runtime::Runtime;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

/// One opened data directory: the runtime plus the exclusive `server.lock` that keeps a
/// second `serve` or `direct` process off the same directory. The lock is released once the
/// engine and every local authority derived from it are dropped.
pub struct Engine {
    pub runtime: Runtime,
    _lock: std::sync::Arc<firemage_runtime_host::DataDirectoryLock>,
}

impl Engine {
    /// The `serve` startup sequence: rustls provider, validated config, canonical 0700 data
    /// dir, `server.lock`, database connections in the configured journal mode and migrations,
    /// egress catalog migration.
    pub async fn open(mut config: Server) -> anyhow::Result<Self> {
        let _ = rustls::crypto::ring::default_provider().install_default();
        firemage_config::ensure_no_legacy_outbound_environment()?;
        config.validate()?;
        tokio::fs::create_dir_all(config.data_dir()).await?;
        config.data_dir = Some(tokio::fs::canonicalize(config.data_dir()).await?);
        tokio::fs::set_permissions(config.data_dir(), std::fs::Permissions::from_mode(0o700))
            .await?;
        let lock = if let Some(lock) = crate::update_lock::inherited(&config.data_dir())? {
            lock
        } else {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .mode(0o600)
                .open(config.data_dir().join("server.lock"))?
        };
        lock.try_lock().map_err(|error| match error {
            std::fs::TryLockError::WouldBlock => {
                anyhow::anyhow!("another Firemage process is using this data directory")
            }
            std::fs::TryLockError::Error(error) => {
                anyhow::Error::new(error).context("cannot lock the data directory")
            }
        })?;
        let lock = firemage_runtime_host::DataDirectoryLock::new(lock);
        crate::UpdateJournal::before_database(&config.data_dir())?;
        let started = std::time::Instant::now();
        firemage_queries::ensure_outbound_migration_preflight(
            &config.database(),
            config.egress_upstream.is_some() || config.outbound_proxy_owner.is_some(),
        )
        .await?;
        let store = firemage_trace_context::operation_result(
            firemage_trace_context::Operation::StartupMigrations,
            firemage_queries::connect_store(&config.database(), config.database_journal()),
        )
        .await?;
        let mut runtime = Runtime::new(store.writer, config).with_reads(store.reader);
        runtime.ensure_outbound_migration_ready().await?;
        runtime.config.outbound_configuration_version = Some(1);
        firemage_queries::interrupt_websocket_events(&runtime.db).await?;
        firemage_queries::interrupt_service_events(&runtime.db).await?;
        runtime.sweep_private_temps()?;
        if let Err(error) = firemage_runtime_catalog::recover_catalog_publications(&runtime).await {
            tracing::warn!(error = %format_args!("{error:#}"), "interrupted catalog publication recovery deferred");
        }
        if let Err(error) = runtime.recover_snapshot_work().await {
            tracing::warn!(error = %format_args!("{error:#}"), "interrupted snapshot work recovery failed");
        }
        runtime.migrate_egress_catalog().await?;
        tracing::info!(
            elapsed_ms = started.elapsed().as_millis() as u64,
            "database ready"
        );
        Ok(Self {
            runtime,
            _lock: lock,
        })
    }
    /// A duplicate of `server.lock` that keeps the directory locked after the engine drops.
    pub fn retained_lock(&self) -> anyhow::Result<std::fs::File> {
        Ok(self._lock.file().try_clone()?)
    }
    /// Local Hardware authority is tied to this engine's retained data-directory lock.
    pub async fn hardware_actor(
        &self,
        owner: &str,
    ) -> anyhow::Result<firemage_runtime_hardware::HardwareActor> {
        self.runtime
            .hardware()
            .hardware_actor_for_locked_engine(owner, &self._lock)
            .await
    }
    /// Activates direct resource fetches under the fixed owner and the retained exclusive lock.
    pub async fn authorize_direct_resources(&mut self, owner: &str) -> anyhow::Result<()> {
        self.runtime
            .authorize_locked_resource_owner(owner, &self._lock)
            .await
    }
    /// Effective configuration with the canonical data directory.
    pub fn config(&self) -> &Server {
        &self.runtime.config
    }
}
