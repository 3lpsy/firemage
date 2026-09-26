use crate::backend::Backend;
use firemage_wire::{ActivityEntry, HostSummary};

impl Backend {
    /// Under direct the summary also carries preflight findings for the whole host scope.
    pub async fn host_summary(&self) -> anyhow::Result<HostSummary> {
        match self {
            Self::Remote(client) => client.get("/v1/host").await,
            Self::Direct(direct) => {
                let mut summary = firemage_engine::summary(direct.runtime(), None).await?;
                let config = direct.engine.config();
                summary.findings =
                    firemage_engine::report(config, &firemage_engine::Scope::host(config)).findings;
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
    pub async fn activity(&self) -> anyhow::Result<Vec<ActivityEntry>> {
        match self {
            Self::Remote(client) => client.get("/v1/activity").await,
            Self::Direct(direct) => {
                firemage_queries::activity_entries(&direct.runtime().db, None).await
            }
        }
    }
}
