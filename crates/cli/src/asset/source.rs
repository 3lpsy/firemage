use anyhow::Context;
use firemage_cli_support::backend::Backend;
use firemage_cli_support::{outbound_args, print, resolve};
use firemage_wire::{
    AssetSourceAuth, FileAssetGitImport, FileAssetSourceUpdate, GitReference, GitSourceOptions,
};
use serde::de::DeserializeOwned;
use std::{
    io::Read,
    path::{Path, PathBuf},
};

#[derive(clap::Args)]
pub struct GitArgs {
    pub url: String,
    #[arg(long)]
    pub alias: String,
    #[command(flatten)]
    pub connection: outbound_args::OutboundArgs,
    #[arg(long, conflicts_with_all = ["tag", "commit"])]
    pub branch: Option<String>,
    #[arg(long, conflicts_with = "commit")]
    pub tag: Option<String>,
    #[arg(long)]
    pub commit: Option<String>,
    #[arg(long)]
    pub submodules: bool,
    /// JSON or TOML authentication configuration containing Secret names only.
    #[arg(long)]
    pub auth_file: Option<PathBuf>,
}

pub(super) async fn git(args: GitArgs, backend: &Backend) -> anyhow::Result<()> {
    let reference = match (args.branch, args.tag, args.commit) {
        (Some(name), _, _) => GitReference::Branch { name },
        (_, Some(name), _) => GitReference::Tag { name },
        (_, _, Some(commit)) => GitReference::Commit { commit },
        _ => GitReference::DefaultBranch,
    };
    let input = FileAssetGitImport {
        alias: args.alias,
        url: args.url,
        connection: args.connection.resolve(backend).await?,
        auth: auth(args.auth_file.as_deref())?,
        git: GitSourceOptions {
            reference,
            submodules: args.submodules,
        },
    };
    input.validate()?;
    print(&backend.import_git_asset(input).await?)
}

pub(super) async fn edit(id: &str, file: &Path, backend: &Backend) -> anyhow::Result<()> {
    let mut input: FileAssetSourceUpdate = read(file)?;
    input.connection.validate()?;
    input.auth.validate()?;
    if let Some(git) = &input.git {
        git.validate()?;
    }
    if let firemage_wire::OutboundRoute::Proxy { proxy } = &mut input.connection.route {
        *proxy = resolve::proxy(backend, proxy).await?;
    }
    print(&backend.update_file_asset_source(id, input).await?)
}

pub(super) fn auth(file: Option<&Path>) -> anyhow::Result<AssetSourceAuth> {
    let auth: AssetSourceAuth = file.map(read).transpose()?.unwrap_or_default();
    auth.validate()?;
    Ok(auth)
}

fn read<T: DeserializeOwned>(path: &Path) -> anyhow::Result<T> {
    let file = std::fs::File::open(path).with_context(|| format!("reading {}", path.display()))?;
    anyhow::ensure!(
        file.metadata()?.is_file() && file.metadata()?.len() <= 1024 * 1024,
        "asset source configuration must be a regular file up to 1 MiB"
    );
    let mut text = String::new();
    file.take(1024 * 1024 + 1).read_to_string(&mut text)?;
    anyhow::ensure!(
        text.len() <= 1024 * 1024,
        "asset source configuration exceeds 1 MiB"
    );
    if path
        .extension()
        .is_some_and(|extension| extension == "json")
    {
        serde_json::from_str(&text).map_err(|error| {
            anyhow::anyhow!(
                "invalid asset source JSON at line {}, column {}",
                error.line(),
                error.column()
            )
        })
    } else {
        firemage_redact::from_toml(&text).context("invalid asset source TOML")
    }
}
