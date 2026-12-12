use firemage_cli_support::backend::Backend;
use firemage_cli_support::{guest, resolve, save_new};
use firemage_wire::ensure_guest_inode;
use std::path::PathBuf;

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
            let id = &resolve::vm(backend, &id).await?;
            let run = resolve::run(backend, id, run.as_deref()).await?;
            let run = run.as_deref();
            let listing = guest::list(backend, id, guest_path.as_deref(), run).await?;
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
            let id = &resolve::vm(backend, &id).await?;
            let run = resolve::run(backend, id, run.as_deref()).await?;
            let run = run.as_deref();
            let bytes = guest::read_file(backend, id, &guest_path, run)
                .await?
                .ok_or_else(|| anyhow::anyhow!("{guest_path}: not found"))?;
            save_new(&output, &bytes)
        }
        Command::Download {
            id,
            inode,
            output,
            run,
        } => {
            ensure_guest_inode(inode)?;
            let id = &resolve::vm(backend, &id).await?;
            let run = resolve::run(backend, id, run.as_deref()).await?;
            let run = run.as_deref();
            save_new(&output, &backend.guest_download(id, inode, run).await?)
        }
    }
}
