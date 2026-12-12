use crate::backend::Backend;
use firemage_wire::{CatalogUpstreamProxy, UpstreamProxyInput, UpstreamProxyUpdate};

impl Backend {
    pub async fn catalog_proxies(&self) -> anyhow::Result<Vec<CatalogUpstreamProxy>> {
        match self {
            Self::Remote(client) => client.get("/v1/egress/proxies").await,
            Self::Direct(direct) => direct.runtime().catalog_proxies(Some(&direct.owner)).await,
        }
    }
    pub async fn catalog_proxy(&self, id: &str) -> anyhow::Result<CatalogUpstreamProxy> {
        match self {
            Self::Remote(client) => client.get(&format!("/v1/egress/proxies/{id}")).await,
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .catalog_proxy(Some(&direct.owner), id)
                    .await
            }
        }
    }
    pub async fn create_upstream_proxy(
        &self,
        input: UpstreamProxyInput,
    ) -> anyhow::Result<CatalogUpstreamProxy> {
        match self {
            Self::Remote(client) => client.post("/v1/egress/proxies", &input).await,
            Self::Direct(direct) => {
                let row = direct
                    .runtime()
                    .create_upstream_proxy(&direct.owner, input)
                    .await?;
                direct.record("egress.proxy.create", &row.id).await?;
                direct.runtime().proxy_view(row).await
            }
        }
    }
    pub async fn update_upstream_proxy(
        &self,
        id: &str,
        input: UpstreamProxyUpdate,
    ) -> anyhow::Result<CatalogUpstreamProxy> {
        match self {
            Self::Remote(client) => {
                client
                    .request("PUT", &format!("/v1/egress/proxies/{id}"), Some(&input))
                    .await
            }
            Self::Direct(direct) => {
                let row = direct
                    .runtime()
                    .update_upstream_proxy(&direct.owner, id, input)
                    .await?;
                direct.record("egress.proxy.update", id).await?;
                direct.runtime().proxy_view(row).await
            }
        }
    }
    pub async fn delete_upstream_proxy(&self, id: &str) -> anyhow::Result<()> {
        match self {
            Self::Remote(client) => {
                client.delete(&format!("/v1/egress/proxies/{id}")).await?;
            }
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .delete_upstream_proxy(&direct.owner, id)
                    .await?;
                direct.record("egress.proxy.delete", id).await?;
            }
        }
        Ok(())
    }
}
