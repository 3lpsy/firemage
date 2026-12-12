use crate::CredentialRuntime;
use firemage_wire::*;

impl CredentialRuntime {
    pub async fn server_trusts(&self, owner: &str) -> anyhow::Result<Vec<ServerTrust>> {
        let mut rows = Vec::new();
        for row in firemage_queries::server_trusts(self.db(), owner).await? {
            rows.push(self.server_trust_view(row).await?);
        }
        Ok(rows)
    }

    pub async fn server_trust(&self, owner: &str, id: &str) -> anyhow::Result<ServerTrust> {
        self.server_trust_view(firemage_queries::server_trust(self.db(), owner, id).await?)
            .await
    }

    pub(super) async fn server_trust_view(
        &self,
        stored: firemage_orm::managed_server_trust::Model,
    ) -> anyhow::Result<ServerTrust> {
        let mut trust: ServerTrust = serde_json::from_str(&stored.spec)?;
        trust.binding_count = 0;
        for binding in
            firemage_queries::owner_identity_bindings(self.db(), &stored.owner_id).await?
        {
            let input: IdentityBindingInput = serde_json::from_str(&binding.spec)?;
            if input.ssh.is_some_and(|ssh| ssh.trust_id == trust.id) {
                trust.binding_count += 1;
            }
        }
        trust.binding_count += self
            .credential_egress_references(&stored.owner_id, &trust.id, true)
            .await?
            .len() as u64;
        Ok(trust)
    }

    pub async fn create_server_trust(
        &self,
        owner: &str,
        input: TrustInput,
    ) -> anyhow::Result<ServerTrust> {
        input.validate()?;
        self.host
            .ensure_explicit_trust_route(&input.configuration)?;
        firemage_queries::user(self.db(), owner).await?;
        let _catalog = self.lock("managed-identities").await;
        let row = self
            .prepare_server_trust(owner, uuid::Uuid::new_v4().to_string(), 1, input, None)
            .await?;
        let result = {
            let _assets = self.lock("file-assets").await;
            firemage_queries::publish_server_trust_with_event(
                self.db(),
                owner,
                0,
                &row,
                Some(&super::audit::trust_event(owner, None, &row)),
            )
            .await
        };
        if let Err(error) = result {
            self.remove_unpublished_identity_assets(owner, &row.public_material)
                .await;
            return Err(error);
        }
        Ok(row)
    }

    pub async fn update_server_trust(
        &self,
        owner: &str,
        id: &str,
        input: TrustUpdate,
    ) -> anyhow::Result<ServerTrust> {
        input.input.validate()?;
        self.host
            .ensure_explicit_trust_route(&input.input.configuration)?;
        let catalog = self.lock("managed-identities").await;
        let previous = self.server_trust(owner, id).await?;
        if previous.generation != input.generation {
            return Err(firemage_queries::CatalogRevisionConflict.into());
        }
        let mut expected = input.expected_fingerprints;
        let mut current = previous.fingerprints.clone();
        expected.sort();
        current.sort();
        firemage_errors::ensure_state!(
            expected == current,
            "server trust fingerprints changed; review the current fingerprints before replacing trust"
        );
        firemage_errors::ensure_valid!(
            std::mem::discriminant(&previous.configuration)
                == std::mem::discriminant(&input.input.configuration),
            "server trust protocol cannot change; create a separate trust record"
        );
        let row = self
            .prepare_server_trust(
                owner,
                id.into(),
                input
                    .generation
                    .checked_add(1)
                    .ok_or_else(|| anyhow::anyhow!("trust generation exhausted"))?,
                input.input,
                Some(&previous),
            )
            .await?;
        firemage_errors::ensure_valid!(
            previous.fingerprints.is_empty() || !row.fingerprints.is_empty(),
            "established server trust cannot be cleared; import a verified replacement key"
        );
        if let Err(error) = self.fence_server_trust(owner, id).await {
            self.remove_unpublished_identity_assets(owner, &row.public_material)
                .await;
            return Err(error);
        }
        let result = {
            let _assets = self.lock("file-assets").await;
            firemage_queries::publish_server_trust_with_event(
                self.db(),
                owner,
                input.generation,
                &row,
                Some(&super::audit::trust_event(owner, Some(&previous), &row)),
            )
            .await
        };
        if let Err(error) = result {
            self.remove_unpublished_identity_assets(owner, &row.public_material)
                .await;
            return Err(error);
        }
        drop(catalog);
        self.refresh_server_trust_vms(owner, id).await?;
        self.server_trust(owner, id).await
    }

    pub async fn delete_server_trust(&self, owner: &str, id: &str) -> anyhow::Result<()> {
        let _catalog = self.lock("managed-identities").await;
        firemage_errors::ensure_state!(
            self.server_trust(owner, id).await?.binding_count == 0,
            "server trust is in use; remove its VM bindings and egress policy references first"
        );
        self.ensure_trust_egress_unreferenced(owner, id).await?;
        self.fence_server_trust(owner, id).await?;
        firemage_queries::delete_server_trust(self.db(), owner, id).await
    }
}
