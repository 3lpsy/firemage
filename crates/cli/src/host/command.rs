use crate::backend::Backend;
use std::path::PathBuf;

#[derive(clap::Subcommand)]
pub enum Command {
    /// Download the egress interception CA certificate (PEM); prints it without OUTPUT.
    Ca { output: Option<PathBuf> },
    /// Shared OCI layer cache usage per registry repository (admin).
    ImageCache {
        #[command(subcommand)]
        command: Option<ImageCacheCommand>,
    },
}

#[derive(clap::Subcommand)]
pub enum ImageCacheCommand {
    /// Evict least recently used blobs down to `oci_cache_max_bytes`.
    Prune {
        /// Remove every blob that no running pull is using.
        #[arg(long)]
        all: bool,
    },
}

pub async fn run(command: Option<Command>, backend: &Backend) -> anyhow::Result<()> {
    match command {
        None => crate::print(&backend.host_summary().await?),
        Some(Command::Ca { output }) => {
            let pem = backend.egress_ca().await?;
            match output {
                Some(path) => crate::save_new(&path, pem.as_bytes()),
                None => {
                    print!("{pem}");
                    Ok(())
                }
            }
        }
        Some(Command::ImageCache { command: None }) => crate::print(&backend.image_cache().await?),
        Some(Command::ImageCache {
            command: Some(ImageCacheCommand::Prune { all }),
        }) => crate::print(&backend.prune_image_cache(all).await?),
    }
}

pub async fn activity(backend: &Backend) -> anyhow::Result<()> {
    crate::print(&backend.activity().await?)
}
