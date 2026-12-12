use crate::backend::Backend;
use firemage_wire::{Network, NetworkAttachment, NetworkSpec};

impl Backend {
    pub async fn networks(&self) -> anyhow::Result<Vec<Network>> {
        match self {
            Self::Remote(client) => client.get("/v1/networks").await,
            Self::Direct(direct) => direct.runtime().networks(Some(&direct.owner)).await,
        }
    }
    pub async fn network(&self, name: &str) -> anyhow::Result<Network> {
        match self {
            Self::Remote(client) => client.get(&format!("/v1/networks/{name}")).await,
            Self::Direct(direct) => direct.runtime().network(Some(&direct.owner), name).await,
        }
    }
    pub async fn create_network(&self, spec: NetworkSpec) -> anyhow::Result<Network> {
        match self {
            Self::Remote(client) => client.post("/v1/networks", &spec).await,
            Self::Direct(direct) => {
                let network = direct.runtime().create_network(&direct.owner, spec).await?;
                direct.record("network.create", &network.spec.name).await?;
                Ok(network)
            }
        }
    }
    pub async fn update_network(&self, name: &str, spec: NetworkSpec) -> anyhow::Result<Network> {
        match self {
            Self::Remote(client) => {
                client
                    .request("PUT", &format!("/v1/networks/{name}"), Some(&spec))
                    .await
            }
            Self::Direct(direct) => {
                let network = direct
                    .runtime()
                    .update_network(&direct.owner, name, spec)
                    .await?;
                direct.record("network.update", name).await?;
                Ok(network)
            }
        }
    }
    pub async fn delete_network(&self, name: &str) -> anyhow::Result<()> {
        match self {
            Self::Remote(client) => {
                client.delete(&format!("/v1/networks/{name}")).await?;
            }
            Self::Direct(direct) => {
                direct.runtime().delete_network(&direct.owner, name).await?;
                direct.record("network.delete", name).await?;
            }
        }
        Ok(())
    }
    pub async fn suggest_address(
        &self,
        name: &str,
        vm: Option<&str>,
    ) -> anyhow::Result<NetworkAttachment> {
        match self {
            Self::Remote(client) => {
                let query = vm.map(|vm| format!("?vm={vm}")).unwrap_or_default();
                client
                    .get(&format!("/v1/networks/{name}/suggestion{query}"))
                    .await
            }
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .suggest_network_address(&direct.owner, name, vm)
                    .await
            }
        }
    }
}

impl Backend {
    pub async fn network_traffic(
        &self,
        name: &str,
        since: Option<i64>,
        until: Option<i64>,
    ) -> anyhow::Result<firemage_wire::NetworkTraffic> {
        match self {
            Self::Remote(client) => {
                let mut url = reqwest::Url::parse("http://localhost/")?;
                url.set_path(&format!("/v1/networks/{name}/traffic"));
                {
                    let mut pairs = url.query_pairs_mut();
                    if let Some(since) = since {
                        pairs.append_pair("since", &since.to_string());
                    }
                    if let Some(until) = until {
                        pairs.append_pair("until", &until.to_string());
                    }
                }
                let query = url.query().map(|q| format!("?{q}")).unwrap_or_default();
                client
                    .get(&format!("/v1/networks/{name}/traffic{query}"))
                    .await
            }
            Self::Direct(direct) => {
                let until = until.unwrap_or_else(|| firemage_queries::now() * 1000);
                let since = since.unwrap_or(until - 3_600_000).max(0);
                direct
                    .runtime()
                    .netmon()
                    .network_traffic(Some(&direct.owner), name, since, until)
                    .await
            }
        }
    }
    pub async fn clear_network_events(&self) -> anyhow::Result<serde_json::Value> {
        match self {
            Self::Remote(client) => {
                client
                    .post("/v1/network-events/clear", &serde_json::json!({}))
                    .await
            }
            Self::Direct(direct) => {
                let deleted = direct.runtime().netmon().clear_all_network_events().await?;
                direct.record("network.clear", "server").await?;
                Ok(serde_json::json!({"deleted": deleted}))
            }
        }
    }
}
