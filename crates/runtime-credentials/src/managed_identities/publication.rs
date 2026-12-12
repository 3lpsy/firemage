use super::import::Prepared;
use crate::CredentialRuntime;
use firemage_wire::*;

impl CredentialRuntime {
    pub(super) async fn identity_public_assets(
        &self,
        owner: &str,
        id: &str,
        revision: u64,
        prepared: &Prepared,
    ) -> anyhow::Result<Vec<PublicMaterial>> {
        let mut assets = Vec::new();
        let values = [
            ("public-key", Some(prepared.result.public_key.as_str())),
            ("certificate", prepared.result.public_certificate.as_deref()),
            ("csr", prepared.result.public_csr.as_deref()),
        ];
        for (role, value) in values {
            if let Some(value) = value {
                match self
                    .identity_public_asset(owner, id, revision, role, value.as_bytes().to_vec())
                    .await
                {
                    Ok(asset) => assets.push(asset),
                    Err(error) => {
                        self.remove_unpublished_identity_assets(owner, &assets)
                            .await;
                        return Err(error);
                    }
                }
            }
        }
        if let Some(reference) = &prepared.source_certificate {
            assets.push(reference.clone());
        }
        Ok(assets)
    }

    pub(super) async fn identity_public_asset(
        &self,
        owner: &str,
        id: &str,
        revision: u64,
        role: &str,
        bytes: Vec<u8>,
    ) -> anyhow::Result<PublicMaterial> {
        let asset = self
            .assets()
            .upload_file_asset(
                owner,
                FileAssetUpload {
                    alias: format!("cred-{}-{revision}-{role}", &id[..16]),
                    filename: format!("{role}.pub"),
                },
                bytes,
            )
            .await?;
        Ok(PublicMaterial {
            asset_id: asset.id,
            sha256: asset.sha256,
            role: role.into(),
        })
    }

    pub(super) async fn remove_unpublished_identity_assets(
        &self,
        owner: &str,
        assets: &[PublicMaterial],
    ) {
        for asset in assets
            .iter()
            .filter(|asset| asset.role != "source-certificate")
        {
            if let Err(error) = self
                .assets()
                .delete_file_asset(owner, &asset.asset_id)
                .await
            {
                tracing::warn!(asset = asset.asset_id, error = %error, "could not remove unpublished credential asset");
            }
        }
    }
}
