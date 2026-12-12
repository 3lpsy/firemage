use crate::backend::Backend;
use firemage_wire::*;

impl Backend {
    pub async fn server_trusts(&self) -> anyhow::Result<Vec<ServerTrust>> {
        match self {
            Self::Remote(client) => client.server_trusts().await,
            Self::Direct(direct) => direct.runtime().server_trusts(&direct.owner).await,
        }
    }
    pub async fn server_trust(&self, id: &str) -> anyhow::Result<ServerTrust> {
        match self {
            Self::Remote(client) => client.server_trust(id).await,
            Self::Direct(direct) => direct.runtime().server_trust(&direct.owner, id).await,
        }
    }
    pub async fn create_server_trust(&self, input: TrustInput) -> anyhow::Result<ServerTrust> {
        match self {
            Self::Remote(client) => client.create_server_trust(&input).await,
            Self::Direct(direct) => {
                let result = direct
                    .runtime()
                    .create_server_trust(&direct.owner, input)
                    .await?;
                direct.record("server-trust.create", &result.id).await?;
                Ok(result)
            }
        }
    }
    pub async fn update_server_trust(
        &self,
        id: &str,
        input: TrustUpdate,
    ) -> anyhow::Result<ServerTrust> {
        match self {
            Self::Remote(client) => client.update_server_trust(id, &input).await,
            Self::Direct(direct) => {
                let result = direct
                    .runtime()
                    .update_server_trust(&direct.owner, id, input)
                    .await?;
                direct.record("server-trust.update", id).await?;
                Ok(result)
            }
        }
    }
    pub async fn delete_server_trust(&self, id: &str) -> anyhow::Result<()> {
        match self {
            Self::Remote(client) => client.delete_server_trust(id).await,
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .delete_server_trust(&direct.owner, id)
                    .await?;
                direct.record("server-trust.delete", id).await?;
                Ok(())
            }
        }
    }
}
