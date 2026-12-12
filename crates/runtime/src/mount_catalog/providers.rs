use crate::Runtime;
use firemage_wire::{
    CredentialProvider, CredentialProviderInput, CredentialProviderUpdate, ProviderSource,
};

impl Runtime {
    pub async fn validate_provider_source(
        &self,
        owner: &str,
        source: &ProviderSource,
    ) -> anyhow::Result<()> {
        source
            .ensure_valid()
            .map_err(|error| firemage_errors::invalid!("{error}"))?;
        match source {
            ProviderSource::StoredAws { .. } | ProviderSource::VaultKv(_) => {
                for name in source.secret_names() {
                    firemage_queries::secret(&self.db, owner, name).await?;
                }
            }
            ProviderSource::Ec2ImdsV2 { profile } => {
                let policy = self.config.mount_policy();
                let grant = policy.metadata_profiles.get(profile).ok_or_else(|| {
                    firemage_errors::invalid!("metadata profile is not authorized")
                })?;
                firemage_errors::ensure_valid!(
                    grant.owners.iter().any(|id| id == owner),
                    "metadata profile is not authorized for this owner"
                );
                grant.profile.ensure_valid().map_err(anyhow::Error::msg)?;
                if let firemage_wire::OutboundRoute::Proxy { proxy } =
                    &grant.profile.connection.route
                {
                    firemage_queries::upstream_proxy(&self.db, owner, proxy).await?;
                }
            }
        }
        Ok(())
    }
    pub async fn catalog_credential_providers(
        &self,
        owner: &str,
    ) -> anyhow::Result<Vec<CredentialProvider>> {
        firemage_queries::credential_providers(&self.db, owner)
            .await?
            .into_iter()
            .map(provider_view)
            .collect()
    }
    pub async fn catalog_credential_provider(
        &self,
        owner: &str,
        id: &str,
    ) -> anyhow::Result<CredentialProvider> {
        provider_view(firemage_queries::credential_provider(&self.db, owner, id).await?)
    }
    pub async fn create_credential_provider(
        &self,
        owner: &str,
        input: CredentialProviderInput,
    ) -> anyhow::Result<CredentialProvider> {
        firemage_wire::ensure_alias("credential provider name", &input.name)?;
        let _guard = self.lock("mount-catalog").await;
        self.validate_provider_source(owner, &input.source).await?;
        provider_view(firemage_queries::insert_credential_provider(&self.db, owner, &input).await?)
    }
    pub async fn update_credential_provider(
        &self,
        owner: &str,
        id: &str,
        input: CredentialProviderUpdate,
    ) -> anyhow::Result<CredentialProvider> {
        let _guard = self.lock("mount-catalog").await;
        let previous = firemage_queries::credential_provider(&self.db, owner, id).await?;
        let name = &input.input.name;
        firemage_wire::ensure_alias_change("credential provider name", name, Some(&previous.name))?;
        self.validate_provider_source(owner, &input.input.source)
            .await?;
        provider_view(
            firemage_queries::update_credential_provider(&self.db, owner, id, &input).await?,
        )
    }
    pub async fn delete_credential_provider(&self, owner: &str, id: &str) -> anyhow::Result<()> {
        let _guard = self.lock("mount-catalog").await;
        firemage_queries::delete_credential_provider(&self.db, owner, id).await
    }
}
fn provider_view(
    row: firemage_orm::credential_providers::Model,
) -> anyhow::Result<CredentialProvider> {
    Ok(CredentialProvider {
        id: row.id,
        owner_id: row.owner_id,
        revision: row.revision.try_into()?,
        input: CredentialProviderInput {
            name: row.name,
            source: serde_json::from_str(&row.spec)?,
        },
    })
}
