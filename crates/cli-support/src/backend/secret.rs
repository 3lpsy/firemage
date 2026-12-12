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
                        Some(&PutSecret {
                            value,
                            revision: None,
                        }),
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

impl Backend {
    pub async fn put_secret_source(
        &self,
        name: &str,
        input: &firemage_wire::SecretSourceUpdate,
    ) -> anyhow::Result<SecretMetadata> {
        match self {
            Self::Remote(client) => {
                client
                    .request("PUT", &format!("/v1/secrets/{name}/source"), Some(input))
                    .await
            }
            Self::Direct(direct) => {
                let metadata = direct
                    .runtime()
                    .secrets()
                    .await?
                    .put_source(&direct.owner, name, input)
                    .await?;
                direct.record("secret.source", name).await?;
                Ok(metadata)
            }
        }
    }
    pub async fn check_secret(&self, name: &str) -> anyhow::Result<firemage_wire::SecretCheck> {
        match self {
            Self::Remote(client) => {
                client
                    .request("POST", &format!("/v1/secrets/{name}/check"), None::<&()>)
                    .await
            }
            Self::Direct(direct) => {
                let check = direct
                    .runtime()
                    .secrets()
                    .await?
                    .check(&direct.owner, name)
                    .await?;
                direct
                    .record(
                        if check.status == firemage_wire::SecretCheckStatus::Available {
                            "secret.check.available"
                        } else {
                            "secret.check.unavailable"
                        },
                        name,
                    )
                    .await?;
                Ok(check)
            }
        }
    }
    pub async fn refresh_secret(&self, name: &str) -> anyhow::Result<()> {
        match self {
            Self::Remote(client) => {
                let _: () = client
                    .request("POST", &format!("/v1/secrets/{name}/refresh"), None::<&()>)
                    .await?;
            }
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .secrets()
                    .await?
                    .refresh(&direct.owner, name)
                    .await?;
                direct.record("secret.refresh", name).await?;
            }
        }
        Ok(())
    }
}
