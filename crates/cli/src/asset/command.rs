use anyhow::Context;
use firemage_cli_support::backend::Backend;
use firemage_cli_support::{outbound_args, print, resolve, save_new, upload, upsert};
use firemage_wire::{FileAssetImport, FileAssetReplace, FileAssetUpload, ensure_asset_alias};
use std::path::PathBuf;

#[derive(clap::Subcommand)]
pub enum Command {
    /// List uploaded files owned by your account.
    List,
    /// Show the retained remote source and effective DNS without URL query tokens.
    Source {
        id: String,
        /// Apply complete JSON/TOML source settings, including its revision; omit URL to keep it.
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// Fetch the latest remote bytes or selected Git ref into the shared cache.
    #[command(aliases = ["redownload", "pull"])]
    Refresh {
        id: String,
    },
    /// Import an HTTPS or SSH Git checkout into the asset library.
    Git(super::source::GitArgs),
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
        #[command(flatten)]
        connection: outbound_args::OutboundArgs,
        url: String,
        #[arg(long)]
        alias: String,
        #[arg(long)]
        filename: String,
        #[arg(long)]
        sha256: Option<String>,
        /// JSON or TOML authentication configuration containing Secret names only.
        #[arg(long)]
        auth_file: Option<PathBuf>,
        /// Replace the bytes of the asset with that alias if it already exists.
        #[arg(long)]
        replace: bool,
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
        Command::List => print(&backend.file_assets().await?),
        Command::Source { id, file } => {
            let id = resolve::asset(backend, &id).await?;
            match file {
                Some(file) => super::source::edit(&id, &file, backend).await,
                None => print(&backend.file_asset_source(&id).await?),
            }
        }
        Command::Refresh { id } => {
            let id = resolve::asset(backend, &id).await?;
            print(&backend.refresh_file_asset(&id).await?)
        }
        Command::Git(args) => super::source::git(args, backend).await,
        Command::Get { id } => {
            let id = resolve::asset(backend, &id).await?;
            print(&backend.file_asset(&id).await?)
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
            // A create: refuse a name the server would refuse before reading a large file.
            if !replace {
                firemage_wire::ensure_alias("asset alias", &input.alias)?;
            }
            let bytes = upload::read(&file, backend.asset_max_bytes().await?, true)?;
            if replace {
                print(&upsert::asset(backend, input, bytes).await?)
            } else {
                print(&backend.upload_file_asset(input, bytes).await?)
            }
        }
        Command::Import {
            connection,
            url,
            alias,
            filename,
            sha256,
            auth_file,
            replace,
        } => {
            let input = FileAssetImport {
                auth: super::source::auth(auth_file.as_deref())?,
                connection: Some(connection.resolve(backend).await?),
                alias,
                filename,
                url,
                sha256,
            };
            input.validate()?;
            if replace {
                print(&upsert::asset_import(backend, input).await?)
            } else {
                print(&backend.import_file_asset(input).await?)
            }
        }
        Command::Alias { id, alias } => {
            let id = resolve::asset(backend, &id).await?;
            ensure_asset_alias(&alias)?;
            print(&backend.alias_file_asset(&id, alias).await?)
        }
        Command::Replace { id, file, filename } => {
            let id = resolve::asset(backend, &id).await?;
            let input = FileAssetReplace {
                filename: Some(match filename {
                    Some(name) => name,
                    None => basename(&file, "replacement")?,
                }),
            };
            input.validate()?;
            let bytes = upload::read(&file, backend.asset_max_bytes().await?, true)?;
            print(&backend.replace_file_asset(&id, input, bytes).await?)
        }
        Command::Download { id, output } => {
            let id = resolve::asset(backend, &id).await?;
            save_new(&output, &backend.file_asset_content(&id).await?)
        }
        Command::Delete { id } => {
            let id = resolve::asset(backend, &id).await?;
            backend.delete_file_asset(&id).await
        }
    }
}
