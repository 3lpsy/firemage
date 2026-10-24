use anyhow::Context;
use firemage_config::Server;
use firemage_wire::VmAction;
use std::{io::IsTerminal, path::Path};

/// Stops every VM, removes host state (taps, nftables, cgroups, orphan VMMs) and deletes
/// the data directory. Paths configured outside it are listed and left alone.
pub async fn dispose(flags: Server, yes: bool, force: bool) -> anyhow::Result<()> {
    let dir = super::open::data_dir(&flags)?;
    let Ok(meta) = std::fs::symlink_metadata(&dir) else {
        eprintln!("nothing to dispose: {} does not exist", dir.display());
        return Ok(());
    };
    anyhow::ensure!(
        meta.is_dir(),
        "{} is not a directory (symlinks are refused)",
        dir.display()
    );
    let dir = std::fs::canonicalize(&dir)?;
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let cwd = std::env::current_dir().context("current directory")?;
    ensure_safe(&dir, home.as_deref(), &cwd)?;
    let marker = dir.join("firemage.toml").is_file();
    let is_empty = std::fs::read_dir(&dir)?.next().is_none();
    anyhow::ensure!(
        marker || is_empty || force,
        "{} has no firemage.toml; use --force",
        dir.display()
    );
    anyhow::ensure!(
        marker || is_empty || is_layout(&dir),
        "{} has no firemage.db or server.lock; refusing to dispose it even with --force",
        dir.display()
    );
    if !yes {
        anyhow::ensure!(
            std::io::stdin().is_terminal(),
            "dispose needs --yes without a terminal"
        );
        eprint!(
            "Delete {} and everything in it? Type 'yes': ",
            dir.display()
        );
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        anyhow::ensure!(answer.trim() == "yes", "dispose cancelled");
    }
    let config = if marker {
        super::open::settings(&dir, flags)?
    } else {
        flags.merge(Server::direct_defaults(&dir)).pinned_to(&dir)
    };
    config.validate()?;
    for (label, path) in outside_paths(&config, &dir) {
        eprintln!("leaving {label} outside the data directory untouched: {path}");
    }
    let mut issues = Vec::new();
    let mut routing_cleanup =
        config.network_route_table.is_some() || config.network_rule_priority.is_some();
    match firemage_engine::Engine::open(config.clone()).await {
        Ok(engine) => {
            engine.refresh_all().await;
            let runtime = &engine.runtime;
            let mut ids = Vec::new();
            for row in firemage_queries::vms(&runtime.db, None)
                .await
                .unwrap_or_default()
            {
                if !matches!(row.state.as_str(), "defined" | "stopped" | "failed")
                    && let Err(error) = runtime.action(&row.owner_id, &row.id, VmAction::Stop).await
                {
                    issues.push(format!("stop {}: {error}", row.id));
                }
                routing_cleanup |= serde_json::from_str::<firemage_wire::VmSpec>(&row.spec)
                    .is_ok_and(|spec| {
                        spec.network.is_some()
                            && spec.socket.is_none()
                            && spec.security.mode != firemage_wire::IsolationMode::External
                    });
                ids.push(row.id);
            }
            ids.extend(vm_directories(&dir));
            ids.sort();
            ids.dedup();
            match runtime.owned_network_ids().await {
                Ok(owned) => {
                    routing_cleanup |= !owned.is_empty();
                    ids.extend(owned);
                }
                Err(error) => issues.push(format!("network inventory: {error:#}")),
            }
            ids.sort();
            ids.dedup();
            for id in &ids {
                issues.extend(runtime.dispose_host_state(id).await);
            }
            issues.extend(runtime.stop_orphans().await);
            if routing_cleanup && let Err(error) = runtime.cleanup_network_routing().await {
                issues.push(format!("shared routing cleanup: {error:#}"));
            }
        }
        Err(error) => {
            anyhow::ensure!(
                !error.to_string().contains("another Firemage process"),
                "{} is in use: {error}",
                dir.display()
            );
            eprintln!("database unavailable ({error}); cleaning from vms/ only");
            let runtime = firemage_runtime::Runtime::new(
                firemage_queries::connect("sqlite::memory:").await?,
                config,
            );
            let mut ids = vm_directories(&dir);
            match runtime.owned_network_ids().await {
                Ok(owned) => {
                    routing_cleanup |= !owned.is_empty();
                    ids.extend(owned);
                }
                Err(error) => issues.push(format!("network inventory: {error:#}")),
            }
            ids.sort();
            ids.dedup();
            for id in ids {
                issues.extend(runtime.dispose_host_state(&id).await);
            }
            issues.extend(runtime.stop_orphans().await);
            if routing_cleanup && let Err(error) = runtime.cleanup_network_routing().await {
                issues.push(format!("shared routing cleanup: {error:#}"));
            }
        }
    }
    if issues.is_empty()
        && let Err(error) = std::fs::remove_dir_all(&dir)
    {
        issues.push(format!("remove {}: {error}", dir.display()));
    }
    for issue in &issues {
        eprintln!("dispose: {issue}");
    }
    anyhow::ensure!(
        issues.is_empty() && !dir.exists(),
        "dispose left state behind"
    );
    eprintln!("disposed {}", dir.display());
    Ok(())
}

/// Refuses `/`, top-level directories, the home directory and its ancestors, and the
/// current directory and its ancestors.
pub(super) fn ensure_safe(dir: &Path, home: Option<&Path>, cwd: &Path) -> anyhow::Result<()> {
    anyhow::ensure!(
        dir.parent().is_some_and(|parent| parent != Path::new("/")),
        "refusing to dispose / or a top-level directory"
    );
    anyhow::ensure!(
        home.is_none_or(|home| !home.starts_with(dir)),
        "refusing to dispose the home directory or its parent"
    );
    anyhow::ensure!(
        !cwd.starts_with(dir),
        "refusing to dispose the current directory or its parent"
    );
    Ok(())
}
/// A data directory that lost `firemage.toml` still holds the database or the lock.
pub(super) fn is_layout(dir: &Path) -> bool {
    ["firemage.db", "server.lock"]
        .iter()
        .any(|name| dir.join(name).is_file())
}
fn vm_directories(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir.join("vms"))
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.file_name().into_string().ok())
                .filter(|name| firemage_wire::ensure_asset_id(name).is_ok())
                .collect()
        })
        .unwrap_or_default()
}
fn outside_paths(config: &Server, dir: &Path) -> Vec<(&'static str, String)> {
    let mut paths = Vec::new();
    if !config.snapshot_dir().starts_with(dir) {
        paths.push(("snapshot_dir", config.snapshot_dir().display().to_string()));
    }
    if let Some(database) = &config.database {
        paths.push(("database", database.clone()));
    }
    for root in config.local_asset_roots.as_deref().unwrap_or_default() {
        paths.push(("local_asset_roots", root.display().to_string()));
    }
    paths
}
