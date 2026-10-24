use crate::backend::Backend;
use firemage_wire::{SnapshotUpload, ensure_alias};
use std::path::PathBuf;

/// Snapshot library. Saving and restoring a live VM is under `vm snapshot`.
#[derive(clap::Subcommand)]
pub enum Command {
    List,
    Get {
        id: String,
    },
    /// Import a `.fmsnap` archive.
    Upload {
        file: PathBuf,
        #[arg(long)]
        alias: String,
        /// Mark the archive as coming from a trusted source.
        #[arg(long)]
        trusted: bool,
    },
    /// Download an archive to a new local path.
    Download {
        id: String,
        output: PathBuf,
    },
    Trust {
        id: String,
    },
    Delete {
        id: String,
    },
}

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::List => crate::print(&backend.snapshots().await?),
        Command::Get { id } => {
            let id = crate::resolve::snapshot(backend, &id).await?;
            crate::print(&backend.snapshot(&id).await?)
        }
        Command::Upload {
            file,
            alias,
            trusted,
        } => {
            ensure_alias("snapshot alias", &alias)?;
            crate::print(
                &backend
                    .upload_snapshot(SnapshotUpload { alias, trusted }, &file)
                    .await?,
            )
        }
        Command::Download { id, output } => {
            let id = crate::resolve::snapshot(backend, &id).await?;
            backend.download_snapshot(&id, &output).await
        }
        Command::Trust { id } => {
            let id = crate::resolve::snapshot(backend, &id).await?;
            crate::print(&backend.trust_snapshot(&id).await?)
        }
        Command::Delete { id } => {
            let id = crate::resolve::snapshot(backend, &id).await?;
            backend.delete_snapshot(&id).await
        }
    }
}
