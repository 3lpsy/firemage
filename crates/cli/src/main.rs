mod args;
mod asset;
mod credential_provider;
mod direct;
mod doctor;
mod egress;
mod host;
mod internal_worker;
mod kernel;
mod logging;
mod managed_identity;
mod mount;
mod network;
mod secret;
mod server;
mod service_map;
mod snapshot;
mod update_preflight;
mod upstream_proxy;
use anyhow::Context;
use args::{Cli, Command, Resource};
use clap::{CommandFactory, FromArgMatches};
use firemage_cli_manifest as manifest;
use firemage_cli_profile::{self as profile, credentials};
use firemage_cli_support::backend::Backend;
use firemage_cli_vm::{self as vm, hardware};
use std::process::ExitCode;

fn main() -> ExitCode {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--internal-update-preflight")
    {
        return update_preflight::run();
    }
    if let Some(code) = internal_worker::run() {
        return code;
    }
    let matches = Cli::command().get_matches();
    let cli = Cli::from_arg_matches(&matches).unwrap_or_else(|error| error.exit());
    let inputs = profile::Inputs::from_matches(cli.server_profile.clone(), &matches);
    firemage_logging::init(logging::profile(&cli.command));
    let result = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(anyhow::Error::from)
        .and_then(|runtime| runtime.block_on(async_main(cli, inputs)));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            firemage_logging::report_fatal(&error);
            ExitCode::FAILURE
        }
    }
}

async fn async_main(cli: Cli, inputs: profile::Inputs) -> anyhow::Result<()> {
    if cli.command.is_local() {
        inputs.ensure_local()?;
    }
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
                flags: Box::new(args.server.into_settings()),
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
    let resolved = if cli.command.is_local() {
        None
    } else {
        let mode = match &cli.command {
            Command::Login(login) => profile::Mode::Login {
                refresh: login.refresh,
            },
            Command::Authtoken(login) if !login.refresh => profile::Mode::Mint,
            Command::Profile(profile::Command::Show) => profile::Mode::Inspect,
            _ => profile::Mode::Command,
        };
        Some(profile::resolve(
            &inputs,
            cli.client.into_settings(),
            &config.client,
            &path,
            mode,
        )?)
    };
    match cli.command {
        Command::MigrateOutbound {
            dry_run,
            server,
            legacy,
        } => {
            let migration = firemage_engine::OutboundMigration::open(
                legacy.apply(server.into_settings().merge(config.server)),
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
            let overrides = overrides.into_settings();
            let effective = overrides.clone().merge(config.server);
            logging::attach(&effective)?;
            firemage_server::serve_managed(effective, Some(path), overrides).await
        }
        Command::User(args::User::Bootstrap { username, server }) => {
            server::bootstrap(username, server.into_settings().merge(config.server)).await
        }
        Command::Login(login) => {
            credentials::login(
                login.refresh,
                false,
                resolved.context("login requires a client profile")?,
                &path,
            )
            .await
        }
        Command::Authtoken(login) => {
            credentials::login(
                login.refresh,
                true,
                resolved.context("login requires a client profile")?,
                &path,
            )
            .await
        }
        Command::Profile(command) => {
            profile::run(command, &path, &config.client, resolved.as_ref())
        }
        Command::Logout => {
            credentials::logout(
                resolved
                    .as_ref()
                    .context("remote command requires a client profile")?,
            )
            .await
        }
        Command::Apitoken(args::ApiToken::Create {
            name,
            expires_at,
            scope,
            save: true,
        }) => {
            credentials::save_api_key(
                resolved
                    .as_ref()
                    .context("remote command requires a client profile")?,
                &path,
                name,
                expires_at,
                scope,
            )
            .await
        }
        Command::Resource(resource) => {
            let backend = Backend::Remote(
                credentials::client(
                    resolved
                        .as_ref()
                        .context("remote command requires a client profile")?,
                    true,
                )
                .await?,
            );
            run_resource(resource, &backend).await
        }
        Command::Manifest(command) => {
            let backend = Backend::Remote(
                credentials::client(
                    resolved
                        .as_ref()
                        .context("remote command requires a client profile")?,
                    true,
                )
                .await?,
            );
            manifest::run_remote(command, &backend).await
        }
        command => {
            let client = credentials::client(
                resolved
                    .as_ref()
                    .context("remote command requires a client profile")?,
                true,
            )
            .await?;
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
