mod args;
mod asset;
mod backend;
mod client_transport;
mod credential_provider;
mod credentials;
mod direct;
mod doctor;
mod egress;
mod guest;
mod hardware;
mod host;
mod inputs;
mod job_follow;
mod kernel;
mod logging;
mod managed_identity;
mod manifest;
mod mount;
mod network;
mod oidc;
mod outbound_args;
mod outputs;
mod overrides;
mod resolve;
mod secret;
mod server;
mod service_map;
mod snapshot;
mod tail;
mod update_preflight;
mod upload;
mod upsert;
mod upstream_proxy;
mod vm;
use args::{Cli, Command, Resource};
use backend::Backend;
use clap::Parser;
use std::process::ExitCode;

fn main() -> ExitCode {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--internal-update-preflight")
    {
        return update_preflight::run();
    }
    if let Some(code) = internal_worker() {
        return code;
    }
    let cli = Cli::parse();
    firemage_logging::init(logging::profile(&cli.command));
    let result = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(anyhow::Error::from)
        .and_then(|runtime| runtime.block_on(async_main(cli)));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            firemage_logging::report_fatal(&error);
            ExitCode::FAILURE
        }
    }
}

/// Sandboxed helpers re-execute this binary with an internal flag as the first argument; their
/// stderr is relayed into the parent's log.
fn internal_worker() -> Option<ExitCode> {
    use firemage_logging::run_worker;
    Some(match std::env::args().nth(1)?.as_str() {
        "--internal-identity-tls-worker" => {
            run_worker("credential-tls", firemage_identity_tls::run_inherited)
        }
        "--internal-identity-ssh-worker" => {
            run_worker("credential-ssh", firemage_identity_ssh::run_inherited)
        }
        "--internal-identity-import-worker" => {
            run_worker("credential-import", firemage_identity_import::run_inherited)
        }
        "--internal-hardware-worker" => {
            run_worker("hardware", firemage_hardware_worker::run_inherited)
        }
        "--internal-usbfs-adapter" => {
            run_worker("usbfs", firemage_hardware_worker::run_inherited_usbfs)
        }
        "--internal-unix-connector" => {
            run_worker("unix-connector", firemage_unix_tunnel::run_inherited)
        }
        "--internal-mount-worker" => run_worker("mount", firemage_mount_worker::run_inherited),
        "--internal-svcmap-worker" => run_worker("service", firemage_svcmap_worker::run_inherited),
        _ => return None,
    })
}

async fn async_main(cli: Cli) -> anyhow::Result<()> {
    // Daemonless modes never read the client configuration file; `manifest apply` does.
    // Doctor reads the server file itself so a broken one is a report row.
    match cli.command {
        Command::Direct(direct) => return direct::run(*direct).await,
        Command::Doctor(args) => {
            let source = firemage_doctor::Source::Server {
                path: cli
                    .config
                    .clone()
                    .unwrap_or_else(firemage_config::default_path),
                explicit: cli.config.is_some(),
                flags: Box::new(args.server),
            };
            return doctor::run(source, args.flags).await;
        }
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
        Command::MigrateOutbound {
            dry_run,
            server,
            legacy,
        } => {
            let migration = firemage_engine::OutboundMigration::open(
                legacy.apply(server.merge(config.server)),
                &path,
                dry_run,
            )
            .await?;
            if dry_run {
                println!("{}", migration.summary().await?);
            } else {
                migration.apply(&path).await?;
                println!(
                    "Outbound migration complete. Remove legacy proxy overrides before restarting."
                );
            }
            Ok(())
        }
        Command::Serve(overrides) => {
            let overrides = *overrides;
            let effective = overrides.clone().merge(config.server);
            logging::attach(&effective)?;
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
        Resource::Mount(command) => mount::run(command, backend).await,
        Resource::Hardware(command) => hardware::run(command, backend).await,
        Resource::Identity(command) => managed_identity::run(command, backend).await,
        Resource::ServerTrust(command) => managed_identity::run_trust(command, backend).await,
        Resource::ServiceMap(command) => service_map::run(command, backend).await,
        Resource::CredentialProvider(command) => credential_provider::run(command, backend).await,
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
    Ok(firemage_redact::from_toml(&std::fs::read_to_string(path)?)?)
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

mod oidc_transport;
