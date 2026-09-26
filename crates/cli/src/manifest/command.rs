use anyhow::Context;
use firemage_manifest::{
    AssetEntry, Entry, KernelEntry, Manifest, Output, RelPath, SecretEntry, Section, VmEntry,
};
use std::path::{Path, PathBuf};

/// Builds manifests offline; `export` reads a data directory and writes a portable copy.
#[derive(clap::Subcommand)]
pub enum Command {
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
        section: Section,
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

#[derive(clap::Subcommand)]
pub enum Add {
    Kernel {
        #[arg(long)]
        name: String,
        #[arg(long)]
        alias: String,
        #[arg(long, conflicts_with = "url")]
        path: Option<PathBuf>,
        /// Fetch from this HTTPS URL at apply time instead of a local file.
        #[arg(long = "download")]
        url: Option<String>,
        #[arg(long)]
        sha256: Option<String>,
    },
    Asset {
        #[arg(long)]
        alias: String,
        /// Display filename; defaults to the file's basename.
        #[arg(long)]
        filename: Option<String>,
        #[arg(long, conflicts_with = "url")]
        path: Option<PathBuf>,
        /// Fetch from this HTTPS URL at apply time instead of a local file.
        #[arg(long = "download")]
        url: Option<String>,
        #[arg(long)]
        sha256: Option<String>,
    },
    /// A NetworkSpec TOML file, referenced by path or copied inline.
    Network {
        path: PathBuf,
        #[arg(long)]
        inline: bool,
    },
    /// An UpstreamProxyInput TOML file.
    UpstreamProxy {
        path: PathBuf,
        #[arg(long)]
        inline: bool,
    },
    /// A policy TOML file (`alias`, `policy`, optional `upstream_proxy` alias).
    Egress {
        path: PathBuf,
        #[arg(long)]
        inline: bool,
    },
    Secret {
        name: String,
        #[arg(long)]
        env: String,
    },
    /// A portable VM document with declared outputs.
    Vm {
        path: PathBuf,
        #[arg(long)]
        inline: bool,
        #[arg(long = "output")]
        output: Vec<String>,
        #[arg(long = "optional-output")]
        optional_output: Vec<String>,
        /// Boxed: the flag set is large next to the other entry shapes.
        #[command(flatten)]
        overrides: Box<crate::overrides::StartOverrides>,
    },
}

pub async fn run(command: Command) -> anyhow::Result<()> {
    match command {
        Command::Init { file } => {
            anyhow::ensure!(!file.exists(), "{} already exists", file.display());
            write(&file, &Manifest::new())
        }
        Command::Add { file, entry } => {
            let mut manifest = firemage_manifest::parse(&std::fs::read_to_string(&file)?)?;
            let base = file
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            add(&mut manifest, base, entry)?;
            write(&file, &manifest)
        }
        Command::Remove { file, section, key } => {
            let mut manifest = firemage_manifest::parse(&std::fs::read_to_string(&file)?)?;
            manifest.remove(section, &key)?;
            write(&file, &manifest)
        }
        Command::Validate { file } => {
            let resolved = firemage_manifest::load(&file)?.resolve()?;
            for warning in resolved.validate()? {
                eprintln!("warning: {warning}");
            }
            eprintln!("{} is valid ({} VMs)", file.display(), resolved.vms.len());
            Ok(())
        }
        Command::Export { data_dir, output } => super::export::export(&data_dir, &output).await,
    }
}

fn write(file: &Path, manifest: &Manifest) -> anyhow::Result<()> {
    std::fs::write(file, manifest.to_toml()?)?;
    Ok(())
}

/// The manifest-relative form of `path`; it must already be inside the manifest directory.
fn relative(base: &Path, path: &Path) -> anyhow::Result<RelPath> {
    let base = std::fs::canonicalize(base)?;
    let full = std::fs::canonicalize(path).with_context(|| format!("{}", path.display()))?;
    let relative = full.strip_prefix(&base).map_err(|_| {
        anyhow::anyhow!(
            "{} is outside the manifest directory {}",
            path.display(),
            base.display()
        )
    })?;
    RelPath::new(relative.to_string_lossy().into_owned())
}
fn reference<T: serde::de::DeserializeOwned>(
    base: &Path,
    path: &Path,
    inline: bool,
) -> anyhow::Result<Entry<T>> {
    Ok(if inline {
        Entry::Inline(crate::toml_file(path)?)
    } else {
        Entry::File {
            file: relative(base, path)?,
        }
    })
}

fn add(manifest: &mut Manifest, base: &Path, entry: Add) -> anyhow::Result<()> {
    match entry {
        Add::Kernel {
            name,
            alias,
            path,
            url,
            sha256,
        } => manifest.add_kernel(KernelEntry {
            name,
            alias,
            file: path.as_deref().map(|p| relative(base, p)).transpose()?,
            url,
            sha256,
        }),
        Add::Asset {
            alias,
            filename,
            path,
            url,
            sha256,
        } => {
            let filename = match (filename, &path) {
                (Some(name), _) => name,
                (None, Some(path)) => path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .context("asset file needs a UTF-8 name")?
                    .to_owned(),
                (None, None) => anyhow::bail!("--filename is required with --url"),
            };
            manifest.add_asset(AssetEntry {
                alias,
                filename,
                file: path.as_deref().map(|p| relative(base, p)).transpose()?,
                url,
                sha256,
            })
        }
        Add::Network { path, inline } => manifest.add_network(reference(base, &path, inline)?),
        Add::UpstreamProxy { path, inline } => {
            manifest.add_upstream_proxy(reference(base, &path, inline)?)
        }
        Add::Egress { path, inline } => manifest.add_egress(reference(base, &path, inline)?),
        Add::Secret { name, env } => manifest.add_secret(SecretEntry { name, env }),
        Add::Vm {
            path,
            inline,
            output,
            optional_output,
            overrides,
        } => {
            let (file, config) = if inline {
                (None, Some(crate::toml_file(&path)?))
            } else {
                (Some(relative(base, &path)?), None)
            };
            manifest.add_vm(VmEntry {
                userdata_file: None,
                file,
                config,
                outputs: output
                    .into_iter()
                    .map(|path| Output {
                        path,
                        optional: false,
                    })
                    .chain(optional_output.into_iter().map(|path| Output {
                        path,
                        optional: true,
                    }))
                    .collect(),
                overrides: overrides.build()?,
            })
        }
    }
}
