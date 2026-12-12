use crate::CredentialRuntime;
use firemage_wire::*;

impl CredentialRuntime {
    pub async fn import_managed_identity(
        &self,
        owner: &str,
        mut input: IdentityImport,
    ) -> anyhow::Result<ManagedIdentity> {
        let prepared = self.prepare_identity(owner, &mut input, false).await?;
        let _catalog = self.lock("managed-identities").await;
        let id = uuid::Uuid::new_v4().to_string();
        let sealed = self
            .host
            .secrets()
            .await?
            .seal_identity_material(owner, &id, 1, input.purpose, &prepared.private)?
            .into_ciphertext();
        let assets = self
            .identity_public_assets(owner, &id, 1, &prepared)
            .await?;
        let metadata = IdentityRevision {
            revision: 1,
            format_version: 1,
            algorithm: prepared.result.algorithm.clone(),
            fingerprint: prepared.result.fingerprint.clone(),
            public_key_digest: prepared.result.public_key_digest.clone(),
            unlock_mode: input.unlock_mode,
            created_at: firemage_queries::now(),
            certificate: prepared.result.certificate.clone(),
            public_material: assets.clone(),
        };
        let result = {
            let _assets = self.lock("file-assets").await;
            firemage_queries::insert_managed_identity(
                self.db(),
                owner,
                firemage_queries::NewManagedIdentity {
                    id: &id,
                    alias: &input.alias,
                    description: &input.description,
                    purpose: input.purpose,
                    metadata: &metadata,
                    ciphertext: sealed,
                },
            )
            .await
        };
        if let Err(error) = result {
            self.remove_unpublished_identity_assets(owner, &assets)
                .await;
            return Err(error);
        }
        self.managed_identity(owner, &id).await
    }

    pub async fn rotate_managed_identity(
        &self,
        owner: &str,
        id: &str,
        input: IdentityRotate,
    ) -> anyhow::Result<ManagedIdentity> {
        self.replace_identity_material(owner, id, input, false)
            .await
    }

    pub(super) async fn replace_identity_material(
        &self,
        owner: &str,
        id: &str,
        mut input: IdentityRotate,
        replace_certificate: bool,
    ) -> anyhow::Result<ManagedIdentity> {
        let previous = self.managed_identity(owner, id).await?;
        firemage_errors::ensure_valid!(
            previous.purpose == input.material.purpose,
            "credential purpose cannot change"
        );
        let prepared = self
            .prepare_identity(owner, &mut input.material, replace_certificate)
            .await?;
        let catalog = self.lock("managed-identities").await;
        let previous = self.managed_identity(owner, id).await?;
        if previous.generation != input.generation {
            return Err(firemage_queries::CatalogRevisionConflict.into());
        }
        let revision = previous
            .active
            .revision
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("credential revision exhausted"))?;
        let sealed = self
            .host
            .secrets()
            .await?
            .seal_identity_material(owner, id, revision, previous.purpose, &prepared.private)?
            .into_ciphertext();
        let assets = self
            .identity_public_assets(owner, id, revision, &prepared)
            .await?;
        let metadata = IdentityRevision {
            revision,
            format_version: 1,
            algorithm: prepared.result.algorithm.clone(),
            fingerprint: prepared.result.fingerprint.clone(),
            public_key_digest: prepared.result.public_key_digest.clone(),
            unlock_mode: input.material.unlock_mode,
            created_at: firemage_queries::now(),
            certificate: prepared.result.certificate.clone(),
            public_material: assets.clone(),
        };
        if let Err(error) = self.fence_identity(owner, id, &[]).await {
            self.remove_unpublished_identity_assets(owner, &assets)
                .await;
            return Err(error);
        }
        let result = {
            let _assets = self.lock("file-assets").await;
            firemage_queries::rotate_managed_identity(
                self.db(),
                owner,
                id,
                firemage_queries::IdentityRotation {
                    generation: input.generation,
                    metadata: &metadata,
                    ciphertext: sealed,
                    alias: &input.material.alias,
                    description: &input.material.description,
                },
            )
            .await
        };
        if let Err(error) = result {
            self.remove_unpublished_identity_assets(owner, &assets)
                .await;
            return Err(error);
        }
        drop(catalog);
        self.refresh_identity_vms(owner, id).await?;
        self.managed_identity(owner, id).await
    }

    pub async fn update_managed_identity(
        &self,
        owner: &str,
        id: &str,
        input: IdentityUpdate,
    ) -> anyhow::Result<ManagedIdentity> {
        let runtime = self.clone();
        let owner = owner.to_owned();
        let id = id.to_owned();
        firemage_runtime_host::spawn_operation(async move {
            runtime
                .update_managed_identity_inner(&owner, &id, input)
                .await
        })
        .await?
    }
    async fn update_managed_identity_inner(
        &self,
        owner: &str,
        id: &str,
        input: IdentityUpdate,
    ) -> anyhow::Result<ManagedIdentity> {
        ensure_identity_alias(&input.alias)?;
        ensure_identity_text(&input.description, 2048, "description")?;
        let catalog = self.lock("managed-identities").await;
        let previous = self.managed_identity(owner, id).await?;
        if previous.generation != input.generation {
            return Err(firemage_queries::CatalogRevisionConflict.into());
        }
        let authority_changed = previous.enabled != input.enabled;
        if authority_changed {
            self.fence_identity(owner, id, &[]).await?;
        }
        firemage_queries::update_managed_identity(self.db(), owner, id, &input).await?;
        if !authority_changed {
            let updated = self.managed_identity(owner, id).await?;
            self.rebase_identity_metadata(owner, id, &updated).await;
        }
        drop(catalog);
        self.refresh_identity_vms(owner, id).await?;
        self.managed_identity(owner, id).await
    }

    pub async fn delete_managed_identity(&self, owner: &str, id: &str) -> anyhow::Result<()> {
        let _catalog = self.lock("managed-identities").await;
        self.managed_identity(owner, id).await?;
        firemage_errors::ensure_state!(
            firemage_queries::identity_uses(self.db(), owner, id)
                .await?
                .is_empty(),
            "credential is granted to VMs; revoke access before deleting it"
        );
        self.ensure_identity_egress_unreferenced(owner, id).await?;
        self.fence_identity(owner, id, &[]).await?;
        firemage_queries::delete_managed_identity(self.db(), owner, id).await
    }
}
