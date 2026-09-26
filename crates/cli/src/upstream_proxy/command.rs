use crate::backend::Backend;
use firemage_wire::UpstreamProxyUpdate;

/// Upstream proxy catalog. Files hold an `UpstreamProxyInput` in TOML
/// (`alias`, `proxy`, optional `ca_secret`).
#[derive(clap::Subcommand)]
pub enum Command {
    List,
    Get {
        id: String,
    },
    /// Define a proxy from `--file` or `--alias --endpoint [--proxy-username --password-secret]`.
    Create {
        #[command(flatten)]
        input: crate::inputs::ProxyArgs,
        /// Update the proxy with that alias if it already exists.
        #[arg(long)]
        replace: bool,
    },
    /// Replace a proxy; policies and live VMs using it are updated in place.
    Update {
        id: String,
        #[command(flatten)]
        input: crate::inputs::ProxyArgs,
        /// Current revision, from `upstream-proxy get`.
        #[arg(long)]
        revision: u64,
    },
    Delete {
        id: String,
    },
}

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::List => crate::print(&backend.catalog_proxies().await?),
        Command::Get { id } => {
            let id = crate::resolve::proxy(backend, &id).await?;
            crate::print(&backend.catalog_proxy(&id).await?)
        }
        Command::Create { input, replace } => {
            let input = input.input()?;
            if replace {
                crate::print(&crate::upsert::proxy(backend, input).await?)
            } else {
                crate::print(&backend.create_upstream_proxy(input).await?)
            }
        }
        Command::Update {
            id,
            input,
            revision,
        } => {
            let id = crate::resolve::proxy(backend, &id).await?;
            let input = input.input()?;
            crate::print(
                &backend
                    .update_upstream_proxy(&id, UpstreamProxyUpdate { revision, input })
                    .await?,
            )
        }
        Command::Delete { id } => {
            let id = crate::resolve::proxy(backend, &id).await?;
            backend.delete_upstream_proxy(&id).await
        }
    }
}
