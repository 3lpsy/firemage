use anyhow::Context;
use firemage_cli_support::backend::Backend;
use firemage_cli_support::{outbound_args, print, upload};
use firemage_wire::{KERNEL_MAX_BYTES, KernelAlias, KernelImport, ensure_kernel_name};
use std::path::PathBuf;

#[derive(clap::Subcommand)]
pub enum Command {
    List,
    /// Show the retained remote source and effective DNS without URL query tokens.
    Source {
        name: String,
    },
    Get {
        name: String,
    },
    /// Upload a local kernel file. Requires an administrator on a server.
    Upload {
        file: PathBuf,
        /// Catalog name. Defaults to the local file's basename.
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        alias: String,
        /// Keep a kernel of that name if it already exists (kernels are immutable by
        /// name) and align its alias, instead of failing.
        #[arg(long)]
        replace: bool,
    },
    /// Fetch a kernel from a URL on the host, with optional SHA-256 verification.
    Import {
        #[command(flatten)]
        connection: outbound_args::OutboundArgs,
        name: String,
        url: String,
        #[arg(long, default_value = "")]
        sha256: String,
        #[arg(long)]
        alias: String,
        /// Fetch again, update source settings and replace the bytes if they changed.
        #[arg(long)]
        replace: bool,
    },
    /// Set a kernel's unique display alias.
    Alias {
        name: String,
        alias: String,
    },
    /// Delete an unused kernel from disk.
    Delete {
        name: String,
    },
}

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::List => print(&backend.kernels().await?),
        Command::Source { name } => {
            ensure_kernel_name(&name)?;
            print(&backend.kernel_source(&name).await?)
        }
        Command::Get { name } => {
            ensure_kernel_name(&name)?;
            print(&backend.kernel(&name).await?)
        }
        Command::Upload {
            file,
            name,
            alias,
            replace,
        } => {
            let name = name
                .or_else(|| file.file_name()?.to_str().map(str::to_owned))
                .context("provide --name for a file without a UTF-8 basename")?;
            ensure_kernel_name(&name)?;
            KernelAlias {
                alias: Some(alias.clone()),
            }
            .validate()?;
            if replace && let Some(existing) = existing(backend, &name, &alias).await? {
                return print(&existing);
            }
            // Uploads only create; check the new alias before reading the file.
            firemage_wire::ensure_alias("kernel alias", &alias)?;
            let bytes = read_upload(&file)?;
            print(&backend.upload_kernel(&name, &alias, bytes).await?)
        }
        Command::Import {
            connection,
            name,
            url,
            sha256,
            alias,
            replace,
        } => {
            ensure_kernel_name(&name)?;
            KernelAlias {
                alias: Some(alias.clone()),
            }
            .validate()?;
            anyhow::ensure!(
                sha256.is_empty()
                    || (sha256.len() == 64 && sha256.bytes().all(|byte| byte.is_ascii_hexdigit())),
                "SHA-256 must contain 64 hexadecimal characters"
            );
            print(
                &backend
                    .import_kernel(KernelImport {
                        reimport: replace,
                        connection: Some(connection.resolve(backend).await?),
                        name,
                        alias,
                        url,
                        sha256,
                    })
                    .await?,
            )
        }
        Command::Alias { name, alias } => {
            ensure_kernel_name(&name)?;
            let update = KernelAlias { alias: Some(alias) };
            update.validate()?;
            print(&backend.alias_kernel(&name, update).await?)
        }
        Command::Delete { name } => {
            ensure_kernel_name(&name)?;
            backend.delete_kernel(&name).await
        }
    }
}

pub(super) fn read_upload(path: &std::path::Path) -> anyhow::Result<Vec<u8>> {
    upload::read(path, KERNEL_MAX_BYTES, false)
}

/// The kernel already under `name`, with its alias aligned; kernels keep their bytes.
async fn existing(
    backend: &Backend,
    name: &str,
    alias: &str,
) -> anyhow::Result<Option<firemage_wire::Kernel>> {
    let Some(current) = backend
        .kernels()
        .await?
        .into_iter()
        .find(|k| k.name == name)
    else {
        return Ok(None);
    };
    if current.alias.as_deref() == Some(alias) {
        return Ok(Some(current));
    }
    let update = KernelAlias {
        alias: Some(alias.to_owned()),
    };
    Ok(Some(backend.alias_kernel(name, update).await?))
}
