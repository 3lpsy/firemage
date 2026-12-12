use firemage_cli_support::backend::Backend;
use firemage_cli_support::{print, resolve};
use firemage_wire::{AssetAttachment, AssetDirectoryMode, AssetInstallPolicy, AssetRefreshPolicy};

#[derive(clap::Subcommand)]
pub enum Command {
    /// Every file the guest receives: assets, secrets and inline boot files.
    List { id: String },
    /// Attach an asset at an absolute guest path (the VM must be stopped).
    Add {
        id: String,
        asset_id: String,
        destination: String,
        #[arg(long, default_value_t = 0)]
        uid: u32,
        #[arg(long, default_value_t = 0)]
        gid: u32,
        /// Octal permissions.
        #[arg(long, default_value = "644", value_parser = parse_mode)]
        mode: u32,
        /// Use cached bytes or fetch on each prepare/start: cached, on-start.
        #[arg(long, default_value = "cached", value_parser = parse_policy::<AssetRefreshPolicy>)]
        refresh: AssetRefreshPolicy,
        /// Install at every boot or once on this guest disk: every-start, once.
        #[arg(long, default_value = "every-start", value_parser = parse_policy::<AssetInstallPolicy>)]
        install: AssetInstallPolicy,
        /// Git destination contents: replace removes extras; overlay keeps them.
        #[arg(long, default_value = "replace", value_parser = parse_policy::<AssetDirectoryMode>)]
        directory_mode: AssetDirectoryMode,
    },
    /// Detach the asset at a guest path.
    Remove { id: String, destination: String },
}

fn parse_mode(value: &str) -> Result<u32, String> {
    u32::from_str_radix(value, 8).map_err(|_| "mode must be octal".to_owned())
}

fn parse_policy<T: serde::de::DeserializeOwned>(value: &str) -> Result<T, String> {
    serde_json::from_value(serde_json::Value::String(value.replace('-', "_")))
        .map_err(|error| error.to_string())
}

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::List { id } => print(
            &backend
                .attachments(&resolve::vm(backend, &id).await?)
                .await?,
        ),
        Command::Add {
            id,
            asset_id,
            destination,
            uid,
            gid,
            mode,
            refresh,
            install,
            directory_mode,
        } => {
            let asset_id = resolve::asset(backend, &asset_id).await?;
            let attachment = AssetAttachment {
                attachment_id: None,
                asset_id,
                destination,
                uid,
                gid,
                mode,
                refresh,
                install,
                directory_mode,
            };
            attachment.validate()?;
            let vm = backend
                .edit_attachments(&resolve::vm(backend, &id).await?, |attachments| {
                    anyhow::ensure!(
                        !attachments
                            .iter()
                            .any(|a| a.destination == attachment.destination),
                        "destination {} is already attached",
                        attachment.destination
                    );
                    attachments.push(attachment.clone());
                    Ok(())
                })
                .await?;
            print(&vm)
        }
        Command::Remove { id, destination } => {
            let vm = backend
                .edit_attachments(&resolve::vm(backend, &id).await?, |attachments| {
                    let before = attachments.len();
                    attachments.retain(|a| a.destination != destination);
                    anyhow::ensure!(
                        attachments.len() < before,
                        "nothing is attached at {destination}"
                    );
                    Ok(())
                })
                .await?;
            print(&vm)
        }
    }
}
