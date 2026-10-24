use crate::backend::Backend;
use firemage_wire::{EgressPolicyInput, EgressPolicyUpdate};

async fn policy_input(
    backend: &Backend,
    args: crate::inputs::PolicyArgs,
) -> anyhow::Result<EgressPolicyInput> {
    let mut file: crate::inputs::PolicyFile = args.file()?;
    let mut proxies = std::collections::BTreeMap::new();
    for reference in file.policy.proxy_references() {
        proxies.insert(
            reference.to_owned(),
            crate::resolve::proxy(backend, reference).await?,
        );
    }
    file.policy.map_proxy_references(|reference| {
        proxies
            .get(reference)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("upstream proxy not found"))
    })?;
    let input = EgressPolicyInput {
        alias: file.alias,
        policy: file.policy,
    };
    input.validate()?;
    if let Err(warning) = input.policy.ensure_explicit_credential_schemes() {
        eprintln!("warning: {warning}; `any` rules inject credentials over HTTPS only");
    }
    Ok(input)
}

/// Egress policy catalog.
#[derive(clap::Subcommand)]
pub enum Command {
    /// List the host Unix socket grants available to this owner.
    UnixGrants,
    List,
    Get {
        id: String,
    },
    /// Define a policy from `--file` or `--alias --rule ... --tunnel ...`.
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
        Command::UnixGrants => crate::print(&backend.unix_tunnel_grants().await?),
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
