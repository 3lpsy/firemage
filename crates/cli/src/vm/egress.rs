use crate::backend::Backend;
use firemage_wire::{AssignEgressPolicy, EgressStatus, Vm};

#[derive(clap::Subcommand)]
pub enum Command {
    /// Bind a catalog policy by alias or id; a running VM switches routes in place.
    Assign { id: String, policy: String },
    /// Remove the policy binding.
    Clear { id: String },
    /// Inspect effective proxy and tunnel routes.
    Status { id: String },
}

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::Assign { id, policy } => {
            let policy_id = crate::resolve::policy(backend, &policy).await?;
            crate::print(
                &backend
                    .assign_egress_policy(&crate::resolve::vm(backend, &id).await?, Some(policy_id))
                    .await?,
            )
        }
        Command::Clear { id } => crate::print(
            &backend
                .assign_egress_policy(&crate::resolve::vm(backend, &id).await?, None)
                .await?,
        ),
        Command::Status { id } => crate::print(
            &backend
                .egress_status(&crate::resolve::vm(backend, &id).await?)
                .await?,
        ),
    }
}

impl Backend {
    pub async fn egress_status(&self, id: &str) -> anyhow::Result<EgressStatus> {
        match self {
            Self::Remote(client) => client.get(&format!("/v1/vms/{id}/egress")).await,
            Self::Direct(direct) => direct.runtime().egress_status(&direct.owner, id).await,
        }
    }
    pub async fn assign_egress_policy(
        &self,
        id: &str,
        policy_id: Option<String>,
    ) -> anyhow::Result<Vm> {
        match self {
            Self::Remote(client) => {
                client
                    .request(
                        "PUT",
                        &format!("/v1/vms/{id}/egress-policy"),
                        Some(&AssignEgressPolicy { policy_id }),
                    )
                    .await
            }
            Self::Direct(direct) => {
                let vm = direct
                    .runtime()
                    .assign_egress_policy(&direct.owner, id, policy_id)
                    .await?;
                direct.record("vm.egress.policy", id).await?;
                Ok(vm)
            }
        }
    }
}
