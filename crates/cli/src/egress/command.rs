use crate::backend::Backend;
use firemage_wire::{EgressPolicyInput, EgressPolicyUpdate};

async fn policy_input(
    backend: &Backend,
    args: crate::inputs::PolicyArgs,
) -> anyhow::Result<EgressPolicyInput> {
    let file: crate::inputs::PolicyFile = args.file()?;
    anyhow::ensure!(
        file.upstream_proxy.is_none() || file.upstream_proxy_id.is_none(),
        "name the upstream proxy by alias or id, not both"
    );
    let upstream_proxy_id = match file.upstream_proxy {
        Some(alias) => Some(crate::resolve::proxy(backend, &alias).await?),
        None => file.upstream_proxy_id,
    };
    let input = EgressPolicyInput {
        alias: file.alias,
        policy: file.policy,
        upstream_proxy_id,
    };
    input.validate()?;
    Ok(input)
}

/// Egress policy catalog.
#[derive(clap::Subcommand)]
pub enum Command {
    List,
    Get {
        id: String,
    },
    /// Define a policy from `--file` or `--alias [--upstream-proxy] --rule ... --tunnel ...`.
    Create {
        #[command(flatten)]
        input: crate::inputs::PolicyArgs,
        /// Update the policy with that alias if it already exists.
        #[arg(long)]
        replace: bool,
    },
    /// Replace a policy; live VMs using it are updated in place.
    Update {
        id: String,
        #[command(flatten)]
        input: crate::inputs::PolicyArgs,
        /// Current revision, from `egress get`.
        #[arg(long)]
        revision: u64,
    },
    Delete {
        id: String,
    },
}

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::List => crate::print(&backend.catalog_policies().await?),
        Command::Get { id } => {
            let id = crate::resolve::policy(backend, &id).await?;
            crate::print(&backend.catalog_policy(&id).await?)
        }
        Command::Create { input, replace } => {
            let input = policy_input(backend, input).await?;
            if replace {
                crate::print(&crate::upsert::policy(backend, input).await?)
            } else {
                crate::print(&backend.create_egress_policy(input).await?)
            }
        }
        Command::Update {
            id,
            input,
            revision,
        } => {
            let id = crate::resolve::policy(backend, &id).await?;
            let input = policy_input(backend, input).await?;
            crate::print(
                &backend
                    .update_egress_policy(&id, EgressPolicyUpdate { revision, input })
                    .await?,
            )
        }
        Command::Delete { id } => {
            let id = crate::resolve::policy(backend, &id).await?;
            backend.delete_egress_policy(&id).await
        }
    }
}
