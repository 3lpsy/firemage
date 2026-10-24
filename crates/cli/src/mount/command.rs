use crate::backend::Backend;
use std::path::PathBuf;
#[derive(clap::Subcommand)]
pub enum Command {
    List,
    /// Connect a directory on this machine to a remote mount until interrupted.
    Connect {
        id: String,
        path: PathBuf,
        #[arg(long)]
        state: Option<PathBuf>,
        #[arg(long)]
        uid: Option<u32>,
        #[arg(long)]
        gid: Option<u32>,
        /// Accept a directory other than the one this mount last synchronized. VMs keep
        /// their files; each one's next sync merges without deleting anything.
        #[arg(long)]
        rebind: bool,
    },
    /// Retry one VM attachment without restarting its VM or other attachments.
    Retry {
        id: String,
        #[arg(long)]
        vm: String,
    },
    /// Show current progress and retained mount issues for one VM.
    Issues {
        id: String,
        #[arg(long)]
        vm: String,
    },
    Status {
        id: String,
    },
    Grant {
        id: String,
        user: String,
        #[arg(long)]
        write: bool,
    },
    Revoke {
        id: String,
        user: String,
    },
    /// Replace a VM's mount attachments from a TOML file.
    Attachments {
        vm: String,
        #[arg(long)]
        file: PathBuf,
    },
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
        Command::Connect {
            id,
            path,
            state,
            uid,
            gid,
            rebind,
        } => {
            super::connect::connect(
                backend,
                &resolve(backend, &id).await?,
                super::connect::Options {
                    root: path,
                    state,
                    uid,
                    gid,
                    rebind,
                },
            )
            .await
        }
        Command::Retry { id, vm } => crate::print(
            &backend
                .retry_mount(&vm, &resolve(backend, &id).await?)
                .await?,
        ),
        Command::Issues { id, vm } => crate::print(
            &backend
                .mount_diagnostics(&vm, &resolve(backend, &id).await?)
                .await?,
        ),
        Command::Status { id } => {
            crate::print(&backend.mount_status(&resolve(backend, &id).await?).await?)
        }
        Command::Grant { id, user, write } => {
            backend
                .mount_grant(
                    &resolve(backend, &id).await?,
                    firemage_wire::MountGrant {
                        user_id: user,
                        write,
                    },
                )
                .await
        }
        Command::Revoke { id, user } => {
            backend
                .mount_revoke(&resolve(backend, &id).await?, &user)
                .await
        }
        Command::Attachments { vm, file } => {
            crate::print(&backend.mount_assign(&vm, crate::toml_file(&file)?).await?)
        }
        Command::List => crate::print(&backend.catalog_mounts().await?),
        Command::Get { id } => {
            crate::print(&backend.catalog_mount(&resolve(backend, &id).await?).await?)
        }
        Command::Create { file } => {
            crate::print(&backend.create_mount(crate::toml_file(&file)?).await?)
        }
        Command::Update { id, file, revision } => {
            let id = resolve(backend, &id).await?;
            crate::print(
                &backend
                    .update_mount(
                        &id,
                        firemage_wire::MountUpdate {
                            revision,
                            definition: crate::toml_file(&file)?,
                        },
                    )
                    .await?,
            )
        }
        Command::Delete { id } => backend.delete_mount(&resolve(backend, &id).await?).await,
    }
}
pub async fn resolve(backend: &Backend, value: &str) -> anyhow::Result<String> {
    if uuid::Uuid::parse_str(value).is_ok() {
        return Ok(value.into());
    }
    let rows = backend.catalog_mounts().await?;
    let mut matches = rows.into_iter().filter(|row| row.definition.name == value);
    let row = matches
        .next()
        .ok_or_else(|| anyhow::anyhow!("mount not found"))?;
    anyhow::ensure!(matches.next().is_none(), "ambiguous mount name; use its ID");
    Ok(row.id)
}
