use crate::backend::Backend;
use firemage_wire::{Snapshot, SnapshotRestore, SnapshotSave, Vm, VmAction, ensure_alias};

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
            crate::print(
                &backend
                    .save_snapshot(&crate::resolve::vm(backend, &id).await?, alias)
                    .await?,
            )
        }
        Command::Restore { id, snapshot } => {
            let snapshot_id = crate::resolve::snapshot(backend, &snapshot).await?;
            crate::print(
                &backend
                    .restore_snapshot(&crate::resolve::vm(backend, &id).await?, snapshot_id)
                    .await?,
            )
        }
        Command::Export {
            id,
            snapshot_path,
            memory_path,
        } => {
            backend.remote_only("vm snapshot export")?;
            crate::print(
                &backend
                    .action(
                        &crate::resolve::vm(backend, &id).await?,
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
            crate::print(
                &backend
                    .action(
                        &crate::resolve::vm(backend, &id).await?,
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

impl Backend {
    pub async fn save_snapshot(&self, id: &str, alias: String) -> anyhow::Result<Snapshot> {
        let client = self.remote_only("vm snapshot save")?;
        client
            .post(&format!("/v1/vms/{id}/snapshots"), &SnapshotSave { alias })
            .await
    }
    pub async fn restore_snapshot(&self, id: &str, snapshot_id: String) -> anyhow::Result<Vm> {
        let client = self.remote_only("vm snapshot restore")?;
        client
            .post(
                &format!("/v1/vms/{id}/snapshots/restore"),
                &SnapshotRestore { snapshot_id },
            )
            .await
    }
}
