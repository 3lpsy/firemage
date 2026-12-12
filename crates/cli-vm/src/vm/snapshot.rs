use firemage_cli_support::backend::Backend;
use firemage_cli_support::{print, resolve};
use firemage_wire::{VmAction, ensure_alias};

/// Snapshots of one VM. All verbs need a live VMM, so they run against a server only.
#[derive(clap::Subcommand)]
pub enum Command {
    /// Save a paused VM into the snapshot library.
    Save { id: String, alias: String },
    /// Restore a library snapshot (by alias or id) into a stopped VM; it comes back paused.
    Restore { id: String, snapshot: String },
    /// Write raw Firecracker snapshot files (paths inside the VM's snapshot directory).
    Export {
        id: String,
        #[arg(long)]
        snapshot_path: String,
        #[arg(long)]
        memory_path: String,
    },
    /// Load raw Firecracker snapshot files into a fresh VMM.
    Import {
        id: String,
        #[arg(long)]
        snapshot_path: String,
        #[arg(long)]
        memory_path: String,
    },
}

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::Save { id, alias } => {
            ensure_alias("snapshot alias", &alias)?;
            print(
                &backend
                    .save_snapshot(&resolve::vm(backend, &id).await?, alias)
                    .await?,
            )
        }
        Command::Restore { id, snapshot } => {
            let snapshot_id = resolve::snapshot(backend, &snapshot).await?;
            print(
                &backend
                    .restore_snapshot(&resolve::vm(backend, &id).await?, snapshot_id)
                    .await?,
            )
        }
        Command::Export {
            id,
            snapshot_path,
            memory_path,
        } => {
            backend.remote_only("vm snapshot export")?;
            print(
                &backend
                    .action(
                        &resolve::vm(backend, &id).await?,
                        VmAction::Snapshot {
                            snapshot_path,
                            memory_path,
                        },
                    )
                    .await?,
            )
        }
        Command::Import {
            id,
            snapshot_path,
            memory_path,
        } => {
            backend.remote_only("vm snapshot import")?;
            print(
                &backend
                    .action(
                        &resolve::vm(backend, &id).await?,
                        VmAction::Restore {
                            snapshot_path,
                            memory_path,
                        },
                    )
                    .await?,
            )
        }
    }
}
