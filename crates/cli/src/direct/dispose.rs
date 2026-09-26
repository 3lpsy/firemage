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
    ensure_safe(&dir)?;
    let marker = dir.join("firemage.toml").is_file();
    let is_empty = std::fs::read_dir(&dir)?.next().is_none();
    anyhow::ensure!(
        marker || is_empty || force,
        "{} has no firemage.toml; use --force",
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
        Server::direct_defaults(&dir)
    };
    for (label, path) in outside_paths(&config, &dir) {
        eprintln!("leaving {label} outside the data directory untouched: {path}");
    }
    let mut issues = Vec::new();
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
                ids.push(row.id);
            }
            ids.extend(vm_directories(&dir));
            ids.sort();
            ids.dedup();
            issues.extend(runtime.stop_orphans().await);
            for id in &ids {
                issues.extend(runtime.dispose_host_state(id).await);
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
            issues.extend(runtime.stop_orphans().await);
            for id in vm_directories(&dir) {
                issues.extend(runtime.dispose_host_state(&id).await);
            }
        }
    }
    if let Err(error) = std::fs::remove_dir_all(&dir) {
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

fn ensure_safe(dir: &Path) -> anyhow::Result<()> {
    anyhow::ensure!(dir != Path::new("/"), "refusing to dispose /");
    if let Some(home) = std::env::var_os("HOME") {
        anyhow::ensure!(
            dir != Path::new(&home),
            "refusing to dispose the home directory"
        );
    }
    let cwd = std::env::current_dir().context("current directory")?;
    anyhow::ensure!(
        !cwd.starts_with(dir),
        "refusing to dispose the current directory or its parent"
    );
    Ok(())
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
