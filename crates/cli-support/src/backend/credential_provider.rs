use crate::backend::Backend;
use firemage_wire::{CredentialProvider, CredentialProviderInput, CredentialProviderUpdate};
impl Backend {
    pub async fn catalog_credential_providers(&self) -> anyhow::Result<Vec<CredentialProvider>> {
        match self {
            Self::Remote(c) => c.get("/v1/credential-providers").await,
            Self::Direct(d) => d.runtime().catalog_credential_providers(&d.owner).await,
        }
    }
    pub async fn catalog_credential_provider(
        &self,
        id: &str,
    ) -> anyhow::Result<CredentialProvider> {
        firemage_wire::ensure_asset_id(id)?;
        match self {
            Self::Remote(c) => c.get(&format!("/v1/credential-providers/{id}")).await,
            Self::Direct(d) => d.runtime().catalog_credential_provider(&d.owner, id).await,
        }
    }
    pub async fn create_credential_provider(
        &self,
        input: CredentialProviderInput,
    ) -> anyhow::Result<CredentialProvider> {
        match self {
            Self::Remote(c) => c.post("/v1/credential-providers", &input).await,
            Self::Direct(d) => {
                let row = d
                    .runtime()
                    .create_credential_provider(&d.owner, input)
                    .await?;
                d.record("credential_provider.create", &row.id).await?;
                Ok(row)
            }
        }
    }
    pub async fn update_credential_provider(
        &self,
        id: &str,
        input: CredentialProviderUpdate,
    ) -> anyhow::Result<CredentialProvider> {
        firemage_wire::ensure_asset_id(id)?;
        match self {
            Self::Remote(c) => {
                c.request(
                    "PUT",
                    &format!("/v1/credential-providers/{id}"),
                    Some(&input),
                )
                .await
            }
            Self::Direct(d) => {
                let row = d
                    .runtime()
                    .update_credential_provider(&d.owner, id, input)
                    .await?;
                d.record("credential_provider.update", id).await?;
                Ok(row)
            }
        }
    }
    pub async fn delete_credential_provider(&self, id: &str) -> anyhow::Result<()> {
        firemage_wire::ensure_asset_id(id)?;
        match self {
            Self::Remote(c) => {
                c.delete(&format!("/v1/credential-providers/{id}")).await?;
            }
            Self::Direct(d) => {
                d.runtime().delete_credential_provider(&d.owner, id).await?;
                d.record("credential_provider.delete", id).await?;
            }
        }
        Ok(())
    }
}
