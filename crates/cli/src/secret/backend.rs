use crate::backend::Backend;
use firemage_wire::{PutSecret, SecretMetadata};

impl Backend {
    pub async fn secrets(&self) -> anyhow::Result<Vec<SecretMetadata>> {
        match self {
            Self::Remote(client) => client.get("/v1/secrets").await,
            Self::Direct(direct) => direct.runtime().secrets().await?.list(&direct.owner).await,
        }
    }
    pub async fn put_secret(&self, name: &str, value: String) -> anyhow::Result<SecretMetadata> {
        match self {
            Self::Remote(client) => {
                client
                    .request(
                        "PUT",
                        &format!("/v1/secrets/{name}"),
                        Some(&PutSecret { value }),
                    )
                    .await
            }
            Self::Direct(direct) => {
                let metadata = direct
                    .runtime()
                    .secrets()
                    .await?
                    .put(&direct.owner, name, &value)
                    .await?;
                direct.record("secret.put", name).await?;
                Ok(metadata)
            }
        }
    }
    pub async fn delete_secret(&self, name: &str) -> anyhow::Result<()> {
        match self {
            Self::Remote(client) => {
                client.delete(&format!("/v1/secrets/{name}")).await?;
            }
            Self::Direct(direct) => {
                let deleted = direct
                    .runtime()
                    .secrets()
                    .await?
                    .delete(&direct.owner, name)
                    .await?;
                anyhow::ensure!(deleted, "secret not found");
                direct.record("secret.delete", name).await?;
            }
        }
        Ok(())
    }
}
