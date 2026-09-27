use super::add::Add;
use firemage_manifest::Manifest;
use std::path::{Path, PathBuf};

/// `apply` talks to a server; every other verb builds or checks manifests offline.
#[derive(clap::Subcommand)]
pub enum Command {
    /// Apply a manifest through the server: upload file-backed inputs, push secrets, post
    /// the document and run its VMs in order.
    Apply {
        manifest: PathBuf,
        #[arg(long)]
        no_run: bool,
        /// Skip VMs before this name (rerun after a fix).
        #[arg(long)]
        from: Option<String>,
        /// Do not echo the guest serial console to stdout.
        #[arg(long)]
        quiet: bool,
        /// Where declared outputs land: `<dir>/<vm>/<run>/<path>`.
        #[arg(long, default_value = "outputs")]
        output_dir: PathBuf,
        /// Seconds to wait for each VM to stop.
        #[arg(long, default_value_t = 3600)]
        timeout: u64,
    },
    #[command(flatten)]
    Offline(Offline),
}

/// Builds manifests without a data directory or server; `export` reads a data directory.
#[derive(clap::Subcommand)]
pub enum Offline {
    /// Write an empty manifest.
    Init {
        #[arg(short, long, default_value = "manifest.toml")]
        file: PathBuf,
    },
    /// Add an entry; file references are stored relative to the manifest.
    Add {
        #[arg(short, long, default_value = "manifest.toml")]
        file: PathBuf,
        #[command(subcommand)]
        entry: Add,
    },
    /// Remove an entry by name, alias or referenced file.
    Remove {
        #[arg(short, long, default_value = "manifest.toml")]
        file: PathBuf,
        section: firemage_manifest::Section,
        key: String,
    },
    /// Load, resolve references and check the manifest offline.
    Validate { file: PathBuf },
    /// Export a data directory as a manifest with its kernels, assets and VM documents.
    Export {
        #[arg(short = 'd', long, env = "FIREMAGE_DATA_DIR")]
        data_dir: PathBuf,
        #[arg(short, long)]
        output: PathBuf,
    },
}

/// The server-backed verb; offline verbs fall through to `run`.
pub async fn run_remote(command: Command, backend: &crate::backend::Backend) -> anyhow::Result<()> {
    match command {
        Command::Apply {
            manifest,
            no_run,
            from,
            quiet,
            output_dir,
            timeout,
        } => {
            let options = super::apply::ApplyOptions {
                no_run,
                from,
                quiet,
                output_dir,
                timeout,
            };
            super::apply::apply(backend, &manifest, options).await
        }
        Command::Offline(offline) => run(offline).await,
    }
}

pub async fn run(command: Offline) -> anyhow::Result<()> {
    match command {
        Offline::Init { file } => {
            anyhow::ensure!(!file.exists(), "{} already exists", file.display());
            write(&file, &Manifest::new())
        }
        Offline::Add { file, entry } => {
            let mut manifest = firemage_manifest::parse(&std::fs::read_to_string(&file)?)?;
            let base = file
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            super::add::add(&mut manifest, base, entry)?;
            write(&file, &manifest)
        }
        Offline::Remove { file, section, key } => {
            let mut manifest = firemage_manifest::parse(&std::fs::read_to_string(&file)?)?;
            manifest.remove(section, &key)?;
            write(&file, &manifest)
        }
        Offline::Validate { file } => {
            let resolved = firemage_manifest::load(&file)?.resolve()?;
            for warning in resolved.validate()? {
                eprintln!("warning: {warning}");
            }
            eprintln!("{} is valid ({} VMs)", file.display(), resolved.vms.len());
            Ok(())
        }
        Offline::Export { data_dir, output } => super::export::export(&data_dir, &output).await,
    }
}

fn write(file: &Path, manifest: &Manifest) -> anyhow::Result<()> {
    std::fs::write(file, manifest.to_toml()?)?;
    Ok(())
}
