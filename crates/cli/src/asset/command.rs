use crate::backend::Backend;
use anyhow::Context;
use firemage_wire::{FileAssetImport, FileAssetReplace, FileAssetUpload, ensure_asset_alias};
use std::path::PathBuf;

#[derive(clap::Subcommand)]
pub enum Command {
    /// List uploaded files owned by your account.
    List,
    Get {
        id: String,
    },
    /// Upload a reusable file with an alias unique to your account.
    Upload {
        file: PathBuf,
        #[arg(long)]
        alias: String,
        /// Display filename; defaults to the local basename.
        #[arg(long)]
        filename: Option<String>,
        /// Replace the bytes of the asset with that alias if it already exists.
        #[arg(long)]
        replace: bool,
    },
    /// Fetch a file from an HTTPS URL on the host.
    Import {
        url: String,
        #[arg(long)]
        alias: String,
        #[arg(long)]
        filename: String,
        #[arg(long)]
        sha256: Option<String>,
    },
    /// Download a file to a new local path. Existing files are never overwritten.
    Download {
        id: String,
        output: PathBuf,
    },
    /// Change a file's alias without changing VM attachments.
    Alias {
        id: String,
        alias: String,
    },
    /// Replace a file's contents in place. VMs use the new file on their next start.
    Replace {
        id: String,
        file: PathBuf,
        #[arg(long)]
        filename: Option<String>,
    },
    /// Delete an unused file.
    Delete {
        id: String,
    },
}

fn basename(file: &std::path::Path, what: &str) -> anyhow::Result<String> {
    file.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .with_context(|| format!("{what} file must have a UTF-8 filename"))
}

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::List => crate::print(&backend.file_assets().await?),
        Command::Get { id } => {
            let id = crate::resolve::asset(backend, &id).await?;
            crate::print(&backend.file_asset(&id).await?)
        }
        Command::Upload {
            file,
            alias,
            filename,
            replace,
        } => {
            let input = FileAssetUpload {
                alias,
                filename: match filename {
                    Some(name) => name,
                    None => basename(&file, "upload")?,
                },
            };
            input.validate()?;
            let bytes = crate::upload::read(&file, backend.asset_max_bytes().await?, true)?;
            if replace {
                crate::print(&crate::upsert::asset(backend, input, bytes).await?)
            } else {
                crate::print(&backend.upload_file_asset(input, bytes).await?)
            }
        }
        Command::Import {
            url,
            alias,
            filename,
            sha256,
        } => {
            let input = FileAssetImport {
                alias,
                filename,
                url,
                sha256,
            };
            input.validate()?;
            crate::print(&backend.import_file_asset(input).await?)
        }
        Command::Alias { id, alias } => {
            let id = crate::resolve::asset(backend, &id).await?;
            ensure_asset_alias(&alias)?;
            crate::print(&backend.alias_file_asset(&id, alias).await?)
        }
        Command::Replace { id, file, filename } => {
            let id = crate::resolve::asset(backend, &id).await?;
            let input = FileAssetReplace {
                filename: Some(match filename {
                    Some(name) => name,
                    None => basename(&file, "replacement")?,
                }),
            };
            input.validate()?;
            let bytes = crate::upload::read(&file, backend.asset_max_bytes().await?, true)?;
            crate::print(&backend.replace_file_asset(&id, input, bytes).await?)
        }
        Command::Download { id, output } => {
            let id = crate::resolve::asset(backend, &id).await?;
            crate::save_new(&output, &backend.file_asset_content(&id).await?)
        }
        Command::Delete { id } => {
            let id = crate::resolve::asset(backend, &id).await?;
            backend.delete_file_asset(&id).await
        }
    }
}
