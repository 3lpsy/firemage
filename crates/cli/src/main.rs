mod args;
mod asset;
mod backend;
mod credentials;
mod direct;
mod egress;
mod guest;
mod host;
mod inputs;
mod kernel;
mod manifest;
mod network;
mod oidc;
mod outputs;
mod overrides;
mod resolve;
mod secret;
mod server;
mod snapshot;
mod upload;
mod upsert;
mod upstream_proxy;
mod vm;
use args::{Cli, Command, Resource};
use backend::Backend;
use clap::Parser;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    let cli = Cli::parse();
    #[cfg(feature = "tests-infra")]
    if let Command::TestsInfra(options) = cli.command {
        return firemage_tests_infra::run(options);
    }
    // Daemonless modes never read the client configuration file; `manifest apply` does.
    match cli.command {
        Command::Direct(direct) => return direct::run(*direct).await,
        Command::Manifest(manifest::Command::Offline(offline)) => {
            return manifest::run(offline).await;
        }
        _ => {}
    }
    let path = cli
        .config
        .clone()
        .unwrap_or_else(firemage_config::default_path);
    let config = firemage_config::read(
        &path,
        cli.config.is_some() && !matches!(&cli.command, Command::Login(_)),
    )?;
    let client_config = cli.client.merge(config.client.clone());
    match cli.command {
        Command::Serve(overrides) => {
            let overrides = *overrides;
            let effective = overrides.clone().merge(config.server);
            firemage_server::serve_managed(effective, Some(path), overrides).await
        }
        Command::User(args::User::Bootstrap { username, server }) => {
            server::bootstrap(username, server.merge(config.server)).await
        }
        Command::Login(login) => {
            credentials::login(login, false, client_config, config, &path).await
        }
        Command::Authtoken(login) => {
            credentials::login(login, true, client_config, config, &path).await
        }
        Command::Resource(resource) => {
            let backend = Backend::Remote(credentials::client(&client_config, true).await?);
            run_resource(resource, &backend).await
        }
        Command::Manifest(command) => {
            let backend = Backend::Remote(credentials::client(&client_config, true).await?);
            manifest::run_remote(command, &backend).await
        }
        command => {
            let client = credentials::client(&client_config, true).await?;
            server::run(command, &client).await
        }
    }
}

/// Dispatches one shared resource verb to its module; both backends go through here.
pub async fn run_resource(resource: Resource, backend: &Backend) -> anyhow::Result<()> {
    match resource {
        Resource::Kernel(command) => kernel::run(command, backend).await,
        Resource::Asset(command) => asset::run(command, backend).await,
        Resource::Network(command) => network::run(command, backend).await,
        Resource::Egress(command) => egress::run(command, backend).await,
        Resource::UpstreamProxy(command) => upstream_proxy::run(command, backend).await,
        Resource::Secret(command) => secret::run(command, backend).await,
        Resource::Snapshot(command) => snapshot::run(command, backend).await,
        Resource::Vm(command) => vm::run(command, backend).await,
        Resource::Activity => host::activity(backend).await,
        Resource::Host { command } => host::run(command, backend).await,
    }
}
fn print(value: &impl serde::Serialize) -> anyhow::Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}
fn toml_file<T: serde::de::DeserializeOwned>(path: &std::path::Path) -> anyhow::Result<T> {
    Ok(toml::from_str(&std::fs::read_to_string(path)?)?)
}
/// Writes a downloaded file at a new path with private permissions; never overwrites.
fn save_new(path: &std::path::Path, bytes: &[u8]) -> anyhow::Result<()> {
    use anyhow::Context;
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .with_context(|| format!("creating {}", path.display()))?;
    file.write_all(bytes)?;
    eprintln!("Saved {} bytes to {}", bytes.len(), path.display());
    Ok(())
}
