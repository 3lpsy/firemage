//! `manifest add`: one entry per subcommand, file references stored relative to the manifest.
use anyhow::Context;
use firemage_cli_support::{outbound_args, overrides, toml_file};
use firemage_manifest::{
    AssetEntry, Entry, KernelEntry, Manifest, Output, PolicySource, RelPath, VmConfig, VmEntry,
};
use std::path::{Path, PathBuf};

mod secret;

#[derive(clap::Subcommand)]
pub enum Add {
    /// A service map TOML file, with secret names and named VM route references.
    ServiceMap {
        path: PathBuf,
        #[arg(long)]
        inline: bool,
    },
    Mount {
        path: PathBuf,
        #[arg(long)]
        inline: bool,
    },
    CredentialProvider {
        path: PathBuf,
        #[arg(long)]
        inline: bool,
    },
    Kernel {
        #[command(flatten)]
        connection: outbound_args::OutboundArgs,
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
        #[command(flatten)]
        connection: outbound_args::OutboundArgs,
        #[arg(long)]
        alias: String,
        /// Display filename; defaults to the file's basename.
        #[arg(long)]
        filename: Option<String>,
        #[arg(long, conflicts_with = "url", required_unless_present = "url")]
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
    /// A policy TOML file (`alias`, `policy`, with per-rule upstream proxy aliases).
    Egress {
        path: PathBuf,
        #[arg(long)]
        inline: bool,
    },
    /// NAME with its value from `--env` or `--value-file` on every apply, or from neither
    /// (it must already exist); or `--file`, a secrets declaration file.
    Secret {
        #[arg(
            required_unless_present = "declarations",
            conflicts_with = "declarations"
        )]
        name: Option<String>,
        /// Environment variable holding the value.
        #[arg(long, value_name = "VAR", conflicts_with = "value_file")]
        env: Option<String>,
        /// File holding the value, read verbatim; kept as written when absolute or `${VAR}`.
        #[arg(long, value_name = "PATH")]
        value_file: Option<String>,
        /// A declaration file (`secrets = [...]`) to reference, or to copy with --inline.
        #[arg(long = "file", value_name = "FILE", conflicts_with_all = ["env", "value_file"])]
        declarations: Option<PathBuf>,
        /// Copy the --file declarations into the manifest instead of referencing the file.
        // clap waives `requires` when the required arg conflicts with a present one.
        #[arg(long, requires = "declarations", conflicts_with = "name")]
        inline: bool,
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
        overrides: Box<overrides::StartOverrides>,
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
        Entry::Inline(toml_file(path)?)
    } else {
        Entry::File {
            file: relative(base, path)?,
        }
    })
}

pub(super) fn add(manifest: &mut Manifest, base: &Path, entry: Add) -> anyhow::Result<()> {
    match entry {
        Add::ServiceMap { path, inline } => {
            manifest.add_service_map(reference(base, &path, inline)?)
        }
        Add::Mount { path, inline } => manifest.add_mount(reference(base, &path, inline)?),
        Add::CredentialProvider { path, inline } => {
            manifest.add_credential_provider(reference(base, &path, inline)?)
        }
        Add::Kernel {
            connection,
            name,
            alias,
            path,
            url,
            sha256,
        } => manifest.add_kernel(KernelEntry {
            connection: connection.for_remote_source(url.is_some())?,
            name,
            alias,
            file: path.as_deref().map(|p| relative(base, p)).transpose()?,
            url,
            sha256,
        }),
        Add::Asset {
            connection,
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
                auth: Default::default(),
                git: None,
                connection: connection.for_remote_source(url.is_some())?,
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
        Add::Egress { path, inline } => {
            let entry = reference::<PolicySource>(base, &path, inline)?;
            anyhow::ensure!(
                !matches!(&entry, Entry::Inline(source) if source.is_ca_file()),
                "{}: upstream_ca_pem = {{ file }} is relative to this file; add it without --inline",
                path.display()
            );
            manifest.add_egress(entry)
        }
        Add::Secret {
            name,
            env,
            value_file,
            declarations,
            inline,
        } => match (name, declarations) {
            (_, Some(path)) => secret::add_file(manifest, base, &path, inline),
            (Some(name), None) => secret::add(manifest, base, name, env, value_file),
            (None, None) => anyhow::bail!("give NAME or --file"),
        },
        Add::Vm {
            path,
            inline,
            output,
            optional_output,
            overrides,
        } => {
            let (file, config) = if inline {
                let document = toml_file(&path)?;
                (None, Some(VmConfig::Document(Box::new(document))))
            } else {
                (Some(relative(base, &path)?), None)
            };
            manifest.add_vm(VmEntry {
                userdata_file: None,
                file,
                base: None,
                config,
                append: None,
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
