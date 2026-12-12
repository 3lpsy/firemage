use crate::CredentialRuntime;
use base64::{Engine, engine::general_purpose::STANDARD};
use firemage_wire::*;

impl CredentialRuntime {
    pub async fn certify_managed_identity(
        &self,
        owner: &str,
        id: &str,
        mut input: IdentityCertificateUpdate,
    ) -> anyhow::Result<ManagedIdentity> {
        input.validate()?;
        let previous = self.managed_identity(owner, id).await?;
        firemage_errors::ensure_valid!(
            previous.purpose != IdentityPurpose::GitSigning,
            "Git signing keys do not use authentication certificates"
        );
        if previous.generation != input.generation {
            return Err(firemage_queries::CatalogRevisionConflict.into());
        }
        let private = self
            .host
            .secrets()
            .await?
            .open_identity_material(owner, id, previous.active.revision, previous.purpose)
            .await?;
        let material = IdentityImport {
            alias: previous.alias,
            description: previous.description,
            purpose: previous.purpose,
            unlock_mode: previous.active.unlock_mode,
            source: IdentityImportSource::Upload {
                private_key_base64: STANDARD.encode(&*private).into(),
            },
            passphrase: input.passphrase.take(),
            certificate_base64: input.certificate_base64.take(),
            certificate_asset_id: input.certificate_asset_id.take(),
        };
        self.replace_identity_material(
            owner,
            id,
            IdentityRotate {
                generation: input.generation,
                material,
            },
            true,
        )
        .await
    }
}
