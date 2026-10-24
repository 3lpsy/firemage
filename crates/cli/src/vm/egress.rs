use crate::backend::Backend;
use firemage_wire::{AssignEgressPolicy, EgressStatus, Vm};

#[derive(clap::Subcommand)]
pub enum Command {
    /// Bind a catalog policy by alias or id; a running VM switches routes in place.
    Assign {
        id: String,
        #[arg(required = true, num_args = 1..)]
        policies: Vec<String>,
    },
    /// Remove the policy binding.
    Clear { id: String },
    /// Inspect effective proxy and tunnel routes.
    Status { id: String },
}

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::Assign { id, policies } => {
            let mut policy_ids = Vec::new();
            for policy in policies {
                policy_ids.push(crate::resolve::policy(backend, &policy).await?);
            }
            crate::print(
                &backend
                    .assign_egress_policies(&crate::resolve::vm(backend, &id).await?, policy_ids)
                    .await?,
            )
        }
        Command::Clear { id } => crate::print(
            &backend
                .assign_egress_policies(&crate::resolve::vm(backend, &id).await?, Vec::new())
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
    pub async fn assign_egress_policies(
        &self,
        id: &str,
        policy_ids: Vec<String>,
    ) -> anyhow::Result<Vm> {
        match self {
            Self::Remote(client) => {
                client
                    .request(
                        "PUT",
                        &format!("/v1/vms/{id}/egress-policy"),
                        Some(&AssignEgressPolicy {
                            policy_ids: policy_ids.into(),
                        }),
                    )
                    .await
            }
            Self::Direct(direct) => {
                let vm = direct
                    .runtime()
                    .assign_egress_policies(&direct.owner, id, policy_ids)
                    .await?;
                direct.record("vm.egress.policy", id).await?;
                Ok(vm)
            }
        }
    }
}
