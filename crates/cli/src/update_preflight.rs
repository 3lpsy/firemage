use anyhow::Context;
use clap::Parser;
use std::{io::Read, process::ExitCode};

/// Prints only the outermost message, which is Firemage's fixed text; inner causes may quote input.
pub fn run() -> ExitCode {
    match check() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
fn check() -> anyhow::Result<()> {
    let mut bytes = Vec::new();
    std::io::stdin()
        .take(2 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    anyhow::ensure!(
        bytes.len() <= 2 * 1024 * 1024,
        "oversized updater preflight"
    );
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).context("invalid updater preflight input")?;
    let config: firemage_config::Server = serde_json::from_value(value["config"].clone())
        .context("the running configuration does not parse with this version")?;
    config.validate()?;
    // Also validate the configuration and flags that re-execution will actually read.
    let args = std::env::args_os()
        .enumerate()
        .filter(|(index, _)| *index != 1)
        .map(|(_, value)| value);
    let cli = crate::args::Cli::try_parse_from(args).context("invalid serve arguments")?;
    let crate::args::Command::Serve(overrides) = cli.command else {
        anyhow::bail!("update preflight requires serve")
    };
    let path = cli
        .config
        .clone()
        .unwrap_or_else(firemage_config::default_path);
    let stored = firemage_config::read(&path, cli.config.is_some())?;
    let mut restarted = overrides.into_settings().merge(stored.server);
    restarted.validate()?;
    restarted.data_dir = Some(std::fs::canonicalize(restarted.data_dir())?);
    anyhow::ensure!(
        restarted.data_dir() == config.data_dir() && restarted.database() == config.database(),
        "pending data directory or database changes require a manual restart before updating"
    );
    anyhow::ensure!(
        restarted.firemage_guest_bin_path.is_none() && restarted.webui_dir.is_none(),
        "external guest helpers or web assets require a manual update"
    );
    if let Some(path) = value["migration_copy"].as_str() {
        let metadata = std::fs::symlink_metadata(path)?;
        anyhow::ensure!(metadata.is_file(), "migration probe must be regular");
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                let db = firemage_queries::connect(&format!("sqlite://{path}?mode=rw")).await?;
                db.close().await?;
                anyhow::Ok(())
            })?;
    }
    Ok(())
}
