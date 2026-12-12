use firemage_cli_support::backend::Backend;
use firemage_cli_support::{print, toml_file};
use std::path::PathBuf;
#[derive(clap::Subcommand)]
pub enum Command {
    List,
    Get {
        id: String,
    },
    Create {
        #[arg(long)]
        file: PathBuf,
    },
    Update {
        id: String,
        #[arg(long)]
        file: PathBuf,
        #[arg(long)]
        revision: u64,
    },
    Delete {
        id: String,
    },
}
pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::List => print(&backend.catalog_credential_providers().await?),
        Command::Get { id } => print(
            &backend
                .catalog_credential_provider(&resolve(backend, &id).await?)
                .await?,
        ),
        Command::Create { file } => print(
            &backend
                .create_credential_provider(toml_file(&file)?)
                .await?,
        ),
        Command::Update { id, file, revision } => {
            let id = resolve(backend, &id).await?;
            print(
                &backend
                    .update_credential_provider(
                        &id,
                        firemage_wire::CredentialProviderUpdate {
                            revision,
                            input: toml_file(&file)?,
                        },
                    )
                    .await?,
            )
        }
        Command::Delete { id } => {
            backend
                .delete_credential_provider(&resolve(backend, &id).await?)
                .await
        }
    }
}
pub async fn resolve(backend: &Backend, value: &str) -> anyhow::Result<String> {
    if uuid::Uuid::parse_str(value).is_ok() {
        return Ok(value.into());
    }
    let rows = backend.catalog_credential_providers().await?;
    let mut matches = rows.into_iter().filter(|row| row.input.name == value);
    let row = matches
        .next()
        .ok_or_else(|| anyhow::anyhow!("credential_provider not found"))?;
    anyhow::ensure!(
        matches.next().is_none(),
        "ambiguous credential_provider name; use its ID"
    );
    Ok(row.id)
}
