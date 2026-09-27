//! `manifest add`: one entry per subcommand, file references stored relative to the manifest.
use anyhow::Context;
use firemage_manifest::{
    AssetEntry, Entry, KernelEntry, Manifest, Output, RelPath, SecretEntry, VmEntry,
};
use std::path::{Path, PathBuf};

#[derive(clap::Subcommand)]
pub enum Add {
    Kernel {
        #[arg(long)]
        name: String,
        #[arg(long)]
        alias: String,
        #[arg(long, conflicts_with = "url", required_unless_present = "url")]
        path: Option<PathBuf>,
        /// Fetch from this HTTPS URL at apply time instead of a local file.
        #[arg(long = "download", requires = "sha256")]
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
        #[arg(long, conflicts_with = "url", required_unless_present = "url")]
        path: Option<PathBuf>,
        /// Fetch from this HTTPS URL at apply time instead of a local file.
        #[arg(long = "download", requires = "sha256")]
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

pub(super) fn add(manifest: &mut Manifest, base: &Path, entry: Add) -> anyhow::Result<()> {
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
