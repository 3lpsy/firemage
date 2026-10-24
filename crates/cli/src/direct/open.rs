use crate::backend::{Backend, DirectBackend};
use anyhow::Context;
use firemage_config::Server;
use std::path::{Path, PathBuf};

/// The data directory as an absolute path, so `-d review` works from the current directory
/// and every derived path (kernels, assets, sockets) passes the absolute-path checks.
pub fn data_dir(flags: &Server) -> anyhow::Result<PathBuf> {
    let dir = flags
        .data_dir
        .clone()
        .context("direct mode needs a data directory: -d DIR or FIREMAGE_DATA_DIR")?;
    if dir.is_absolute() {
        return Ok(dir);
    }
    std::path::absolute(&dir).with_context(|| format!("resolve {}", dir.display()))
}

/// Effective settings for a data directory: flags over `<dir>/firemage.toml`, with the
/// data, kernel and asset directories always derived from `dir` so a moved dir keeps working.
pub fn settings(dir: &Path, flags: Server) -> anyhow::Result<Server> {
    let path = dir.join("firemage.toml");
    let file = firemage_config::read(&path, true).with_context(|| {
        format!(
            "{} is not a direct data directory; run `firemage direct -d {} init` first",
            dir.display(),
            dir.display()
        )
    })?;
    let config = flags.merge(file.server).pinned_to(dir);
    config.validate()?;
    Ok(config)
}

/// Opens the directory (lock, database, egress recovery) as the fixed direct owner.
pub async fn open(flags: Server) -> anyhow::Result<Backend> {
    let backend = open_readonly(flags).await?;
    backend
        .direct()
        .expect("direct backend")
        .runtime()
        .stop_orphaned_mounts()
        .await?;
    backend
        .direct()
        .expect("direct backend")
        .runtime()
        .recover_live_updates()
        .await?;
    backend
        .direct()
        .expect("direct backend")
        .engine
        .recover_egress()
        .await?;
    Ok(backend)
}

/// Opens without reconciling egress; for reads such as `manifest export`.
pub async fn open_readonly(flags: Server) -> anyhow::Result<Backend> {
    let dir = data_dir(&flags)?;
    let config = settings(&dir, flags)?;
    crate::logging::attach(&config)?;
    let mut engine = firemage_engine::Engine::open(config).await?;
    let owner = firemage_queries::ensure_direct_owner(&engine.runtime.db).await?;
    engine.authorize_direct_resources(&owner.id).await?;
    Ok(Backend::Direct(Box::new(DirectBackend {
        engine,
        owner: owner.id,
    })))
}
