use anyhow::Context;
use firemage_config::{Config, Server};
use std::os::unix::fs::PermissionsExt;

/// Creates a self-contained data directory: `firemage.toml` from the flags, the database with
/// its migrations, the direct owner row and the secrets key. Then reports preflight findings.
pub async fn init(flags: Server, force: bool) -> anyhow::Result<()> {
    let dir = super::open::data_dir(&flags)?;
    std::fs::create_dir_all(&dir)?;
    let dir = std::fs::canonicalize(&dir)?;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    let mut server = flags.merge(Server::direct_defaults(&dir));
    let defaults = Server::direct_defaults(&dir);
    server.data_dir = defaults.data_dir;
    server.kernel_dir = defaults.kernel_dir;
    server.asset_dir = defaults.asset_dir;
    server.validate()?;
    let path = dir.join("firemage.toml");
    anyhow::ensure!(
        force || !path.exists(),
        "{} already exists; use --force to overwrite it",
        path.display()
    );
    if force {
        let _ = std::fs::remove_file(&path);
    }
    let config = Config {
        server: server.clone(),
        client: Default::default(),
    };
    firemage_config::write_private(&path, toml::to_string_pretty(&config)?.as_bytes())
        .with_context(|| format!("writing {}", path.display()))?;
    let engine = firemage_engine::Engine::open(server).await?;
    firemage_queries::ensure_direct_owner(&engine.runtime.db).await?;
    engine.runtime.secrets().await?;
    let config = engine.config();
    super::check::print(&firemage_engine::report(
        config,
        &firemage_engine::Scope::host(config),
    ));
    eprintln!("Initialized {}", dir.display());
    Ok(())
}
