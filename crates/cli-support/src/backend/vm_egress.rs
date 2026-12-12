use crate::backend::Backend;
use firemage_wire::{AssignEgressPolicy, EgressStatus, Vm};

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
