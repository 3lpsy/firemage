use crate::backend::Backend;
use firemage_wire::{
    ActivityEntry, HostSummary, ImageCachePrune, ImageCachePruned, ImageCacheUsage,
};

impl Backend {
    /// Under direct the summary also carries preflight findings for the whole host scope.
    pub async fn host_summary(&self) -> anyhow::Result<HostSummary> {
        match self {
            Self::Remote(client) => client.get("/v1/host").await,
            Self::Direct(direct) => {
                let mut summary = firemage_engine::summary(direct.runtime(), None).await?;
                let config = direct.engine.config();
                summary.findings =
                    firemage_doctor::report(config, &firemage_doctor::Scope::host(config))
                        .host_findings();
                Ok(summary)
            }
        }
    }
    pub async fn egress_ca(&self) -> anyhow::Result<String> {
        match self {
            Self::Remote(client) => {
                let bytes = client.get_bytes("/v1/egress/ca", 1024 * 1024).await?;
                Ok(String::from_utf8(bytes)?)
            }
            Self::Direct(direct) => Ok(direct.runtime().egress().await?.ca_certificate_pem()),
        }
    }
    pub async fn image_cache(&self) -> anyhow::Result<ImageCacheUsage> {
        match self {
            Self::Remote(client) => client.get("/v1/host/image-cache").await,
            Self::Direct(direct) => direct.runtime().image_cache_usage().await,
        }
    }
    pub async fn prune_image_cache(&self, all: bool) -> anyhow::Result<ImageCachePruned> {
        match self {
            Self::Remote(client) => {
                let input = ImageCachePrune { all };
                client.post("/v1/host/image-cache/prune", &input).await
            }
            Self::Direct(direct) => {
                let pruned = direct.runtime().prune_image_cache(all).await?;
                direct.record("image-cache.prune", "image-cache").await?;
                Ok(pruned)
            }
        }
    }
    pub async fn activity(&self) -> anyhow::Result<Vec<ActivityEntry>> {
        match self {
            Self::Remote(client) => client.get("/v1/activity").await,
            Self::Direct(direct) => {
                firemage_queries::activity_entries(&direct.runtime().db, None).await
            }
        }
    }
}
