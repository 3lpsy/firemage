use crate::backend::Backend;
use firemage_wire::{ServiceMapCreate, ServiceMapUpdate};
use std::path::PathBuf;

#[derive(clap::Subcommand)]
pub enum Command {
    List,
    Get {
        id: String,
    },
    Status {
        id: String,
    },
    /// Create a service map from TOML. TLS material is referenced by secret name.
    Create {
        #[arg(long)]
        file: PathBuf,
    },
    /// Replace the definition, retaining VM bindings and omitted IDs of named routes.
    Update {
        id: String,
        #[arg(long)]
        file: PathBuf,
        #[arg(long)]
        revision: u64,
    },
    Delete {
        id: String,
        #[arg(long)]
        revision: u64,
    },
    /// Print portable service-map TOML containing secret references only.
    Export {
        id: String,
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// List connection metadata when service monitoring is enabled.
    Events {
        id: String,
        #[command(flatten)]
        filter: super::events::Filter,
    },
    /// Export connection metadata as JSON lines.
    ExportEvents {
        id: String,
        #[command(flatten)]
        filter: super::events::Filter,
        #[arg(short, long)]
        output: PathBuf,
    },
    ClearEvents {
        id: String,
        #[arg(long)]
        yes: bool,
    },
}

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::List => crate::print(&backend.service_maps().await?),
        Command::Get { id } => {
            crate::print(&backend.service_map(&resolve(backend, &id).await?).await?)
        }
        Command::Status { id } => crate::print(
            &backend
                .service_map_status(&resolve(backend, &id).await?)
                .await?,
        ),
        Command::Create { file } => crate::print(
            &backend
                .create_service_map(ServiceMapCreate {
                    definition: super::file::read(&file, None)?,
                    bindings: Vec::new(),
                })
                .await?,
        ),
        Command::Update { id, file, revision } => {
            let id = resolve(backend, &id).await?;
            let current = backend.service_map(&id).await?;
            anyhow::ensure!(
                revision == current.revision,
                "service map changed; reload before updating"
            );
            let definition = super::file::read(&file, Some(&current.definition))?;
            crate::print(
                &backend
                    .update_service_map(
                        &id,
                        ServiceMapUpdate {
                            revision,
                            definition,
                            bindings: None,
                        },
                    )
                    .await?,
            )
        }
        Command::Delete { id, revision } => {
            backend
                .delete_service_map(&resolve(backend, &id).await?, revision)
                .await
        }
        Command::Export { id, output } => {
            let map = backend.service_map(&resolve(backend, &id).await?).await?;
            let text = toml::to_string_pretty(&map.definition)?;
            if let Some(path) = output {
                crate::save_new(&path, text.as_bytes())?;
            } else {
                print!("{text}");
            }
            Ok(())
        }
        Command::Events { id, filter } => {
            let id = resolve(backend, &id).await?;
            let filter = filter.build(backend, Some(&id)).await?;
            crate::print(&backend.service_events(&id, &filter).await?)
        }
        Command::ExportEvents { id, filter, output } => {
            let id = resolve(backend, &id).await?;
            let filter = filter.build(backend, Some(&id)).await?;
            super::events::export(backend, &id, filter, &output).await
        }
        Command::ClearEvents { id, yes } => {
            anyhow::ensure!(yes, "clearing service history requires --yes");
            let count = backend
                .clear_service_events(&resolve(backend, &id).await?)
                .await?;
            crate::print(&serde_json::json!({"deleted":count}))
        }
    }
}

pub async fn resolve(backend: &Backend, value: &str) -> anyhow::Result<String> {
    if uuid::Uuid::parse_str(value).is_ok() {
        return Ok(value.to_owned());
    }
    backend
        .service_maps()
        .await?
        .into_iter()
        .find(|map| map.definition.alias == value)
        .map(|map| map.id)
        .ok_or_else(|| anyhow::anyhow!("service map not found"))
}
