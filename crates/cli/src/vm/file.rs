use crate::backend::Backend;
use firemage_wire::{GuestDirectory, ensure_guest_inode};
use std::path::PathBuf;
use tokio::io::AsyncReadExt;

#[derive(clap::Subcommand)]
pub enum Command {
    /// List a guest directory (root by default) as `mode uid gid size name`.
    Ls {
        id: String,
        guest_path: Option<String>,
        #[arg(long)]
        run: Option<String>,
    },
    /// Copy one guest file to a new local path.
    Cp {
        id: String,
        guest_path: String,
        output: PathBuf,
        #[arg(long)]
        run: Option<String>,
    },
    /// Copy a guest file by inode (from `vm file ls`).
    Download {
        id: String,
        inode: u32,
        output: PathBuf,
        #[arg(long)]
        run: Option<String>,
    },
}

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::Ls {
            id,
            guest_path,
            run,
        } => {
            let id = &crate::resolve::vm(backend, &id).await?;
            let run = crate::resolve::run(backend, id, run.as_deref()).await?;
            let run = run.as_deref();
            let listing = crate::guest::list(backend, id, guest_path.as_deref(), run).await?;
            for entry in listing.entries {
                println!(
                    "{:o} {} {} {} {}{}",
                    entry.mode,
                    entry.uid,
                    entry.gid,
                    entry.size_bytes.unwrap_or(0),
                    entry.name,
                    if entry.kind == firemage_wire::GuestFileKind::Directory {
                        "/"
                    } else {
                        ""
                    }
                );
            }
            Ok(())
        }
        Command::Cp {
            id,
            guest_path,
            output,
            run,
        } => {
            let id = &crate::resolve::vm(backend, &id).await?;
            let run = crate::resolve::run(backend, id, run.as_deref()).await?;
            let run = run.as_deref();
            let bytes = crate::guest::read_file(backend, id, &guest_path, run)
                .await?
                .ok_or_else(|| anyhow::anyhow!("{guest_path}: not found"))?;
            crate::save_new(&output, &bytes)
        }
        Command::Download {
            id,
            inode,
            output,
            run,
        } => {
            ensure_guest_inode(inode)?;
            let id = &crate::resolve::vm(backend, &id).await?;
            let run = crate::resolve::run(backend, id, run.as_deref()).await?;
            let run = run.as_deref();
            crate::save_new(&output, &backend.guest_download(id, inode, run).await?)
        }
    }
}

fn run_query(run: Option<&str>) -> String {
    run.map(|run| format!("&run={run}")).unwrap_or_default()
}

impl Backend {
    pub async fn guest_directory(
        &self,
        id: &str,
        inode: u32,
        run: Option<&str>,
    ) -> anyhow::Result<GuestDirectory> {
        match self {
            Self::Remote(client) => {
                client
                    .get(&format!(
                        "/v1/vms/{id}/directory?inode={inode}{}",
                        run_query(run)
                    ))
                    .await
            }
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .guest_directory(&direct.owner, id, inode, run)
                    .await
            }
        }
    }
    /// One regular file by inode, type-checked by the runtime and capped at the asset limit.
    pub async fn guest_download(
        &self,
        id: &str,
        inode: u32,
        run: Option<&str>,
    ) -> anyhow::Result<Vec<u8>> {
        match self {
            Self::Remote(client) => {
                let limit = self.asset_max_bytes().await?;
                client
                    .get_bytes(
                        &format!(
                            "/v1/vms/{id}/files/download?inode={inode}{}",
                            run_query(run)
                        ),
                        limit,
                    )
                    .await
            }
            Self::Direct(direct) => {
                let (mut file, size) = direct
                    .runtime()
                    .guest_download(&direct.owner, id, inode, run)
                    .await?;
                let mut bytes = Vec::with_capacity(usize::try_from(size).unwrap_or_default());
                file.read_to_end(&mut bytes).await?;
                Ok(bytes)
            }
        }
    }
}
