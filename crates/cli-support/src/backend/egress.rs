use crate::backend::Backend;
use firemage_wire::{CatalogEgressPolicy, EgressPolicyInput, EgressPolicyUpdate};

impl Backend {
    pub async fn unix_tunnel_grants(
        &self,
    ) -> anyhow::Result<Vec<firemage_wire::UnixTunnelGrantStatus>> {
        match self {
            Self::Remote(client) => client.get("/v1/egress/unix-grants").await,
            // The direct owner is the host operator, so it sees peer identities.
            Self::Direct(direct) => Ok(direct.runtime().unix_tunnel_grants(&direct.owner, true)),
        }
    }
    pub async fn catalog_policies(&self) -> anyhow::Result<Vec<CatalogEgressPolicy>> {
        match self {
            Self::Remote(client) => client.get("/v1/egress/policies").await,
            Self::Direct(direct) => direct.runtime().catalog_policies(Some(&direct.owner)).await,
        }
    }
    pub async fn catalog_policy(&self, id: &str) -> anyhow::Result<CatalogEgressPolicy> {
        match self {
            Self::Remote(client) => client.get(&format!("/v1/egress/policies/{id}")).await,
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .catalog_policy(Some(&direct.owner), id)
                    .await
            }
        }
    }
    pub async fn create_egress_policy(
        &self,
        input: EgressPolicyInput,
    ) -> anyhow::Result<CatalogEgressPolicy> {
        match self {
            Self::Remote(client) => client.post("/v1/egress/policies", &input).await,
            Self::Direct(direct) => {
                let row = direct
                    .runtime()
                    .create_egress_policy(&direct.owner, input)
                    .await?;
                direct.record("egress.policy.create", &row.id).await?;
                direct.runtime().policy_view(row).await
            }
        }
    }
    pub async fn update_egress_policy(
        &self,
        id: &str,
        input: EgressPolicyUpdate,
    ) -> anyhow::Result<CatalogEgressPolicy> {
        match self {
            Self::Remote(client) => {
                client
                    .request("PUT", &format!("/v1/egress/policies/{id}"), Some(&input))
                    .await
            }
            Self::Direct(direct) => {
                let row = direct
                    .runtime()
                    .update_egress_policy(&direct.owner, id, input)
                    .await?;
                direct.record("egress.policy.update", id).await?;
                direct.runtime().policy_view(row).await
            }
        }
    }
    pub async fn delete_egress_policy(&self, id: &str) -> anyhow::Result<()> {
        match self {
            Self::Remote(client) => {
                client.delete(&format!("/v1/egress/policies/{id}")).await?;
            }
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .delete_egress_policy(&direct.owner, id)
                    .await?;
                direct.record("egress.policy.delete", id).await?;
            }
        }
        Ok(())
    }
}
