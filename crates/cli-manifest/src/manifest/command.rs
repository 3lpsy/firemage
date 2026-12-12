use super::add::Add;
use firemage_cli_support::backend;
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
        /// Rebuild the root disk of each existing VM whose document names a different root
        /// image; volumes are kept and root data is lost.
        #[arg(long)]
        rebuild: bool,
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
    Validate {
        file: PathBuf,
        /// Print the document apply would post as TOML on stdout: bases merged, templates
        /// expanded and every `${VAR}` interpolated. Secret values are never read.
        #[arg(long)]
        print: bool,
    },
    /// Export a data directory as a manifest with its kernels, assets and VM documents.
    Export {
        #[arg(short = 'd', long, env = "FIREMAGE_DATA_DIR")]
        data_dir: PathBuf,
        #[arg(short, long)]
        output: PathBuf,
    },
}

/// The server-backed verb; offline verbs fall through to `run`.
pub async fn run_remote(command: Command, backend: &backend::Backend) -> anyhow::Result<()> {
    match command {
        Command::Apply {
            manifest,
            no_run,
            from,
            quiet,
            output_dir,
            timeout,
            rebuild,
        } => {
            let options = super::apply::ApplyOptions {
                no_run,
                from,
                quiet,
                output_dir,
                timeout,
                rebuild,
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
            let base = file
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            edit(&file, |manifest| super::add::add(manifest, base, entry))
        }
        Offline::Remove { file, section, key } => {
            edit(&file, |manifest| manifest.remove(section, &key))
        }
        Offline::Validate { file, print } => {
            let resolved = firemage_manifest::load(&file)?.resolve()?;
            for warning in resolved.validate()? {
                eprintln!("warning: {warning}");
            }
            // Offline there is no library, so this lists what a new data directory refuses.
            let names = resolved.document().new_legacy_names(&Default::default());
            if !names.is_empty() {
                eprintln!(
                    "warning: apply refuses these unless they already exist (new names {}): {}",
                    firemage_wire::ALIAS_RULE,
                    names.join(", ")
                );
            }
            if print {
                print!("{}", resolved.document_toml()?);
            }
            eprintln!("{} is valid ({} VMs)", file.display(), resolved.vms.len());
            Ok(())
        }
        Offline::Export { data_dir, output } => super::export::export(&data_dir, &output).await,
    }
}

/// Rewrites the file from its uninterpolated form, so `${VAR}` and `$$` stay as written and
/// no environment value lands in it.
fn edit(
    file: &Path,
    change: impl FnOnce(&mut Manifest) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let mut manifest = firemage_manifest::parse_raw(&std::fs::read_to_string(file)?)?;
    change(&mut manifest)?;
    write(file, &manifest)
}

fn write(file: &Path, manifest: &Manifest) -> anyhow::Result<()> {
    std::fs::write(file, manifest.to_toml()?)?;
    Ok(())
}
