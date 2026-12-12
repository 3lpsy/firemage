use firemage_cli_support::backend::Backend;
use firemage_cli_support::{print, resolve};

#[derive(clap::Subcommand)]
pub enum Command {
    /// List the runs of a Job VM, newest first.
    List {
        id: String,
    },
    Get {
        id: String,
        run: String,
    },
    /// Delete finished runs with their disks and logs.
    Delete {
        id: String,
        #[arg(required = true)]
        run: Vec<String>,
    },
}

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::List { id } => print(&backend.runs(&resolve::vm(backend, &id).await?).await?),
        Command::Get { id, run } => {
            let id = &resolve::vm(backend, &id).await?;
            let run = resolve::run(backend, id, Some(&run)).await?;
            print(&backend.run(id, &run.unwrap_or_default()).await?)
        }
        Command::Delete { id, run } => {
            let id = &resolve::vm(backend, &id).await?;
            let mut ids = Vec::with_capacity(run.len());
            for reference in &run {
                ids.extend(resolve::run(backend, id, Some(reference)).await?);
            }
            let deleted = backend.delete_runs(id, ids).await?;
            print(&serde_json::json!({"deleted": deleted}))
        }
    }
}
