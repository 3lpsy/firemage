use crate::CredentialRuntime;
use base64::{Engine, engine::general_purpose::STANDARD};
use firemage_wire::*;

impl CredentialRuntime {
    pub(super) async fn prepare_server_trust(
        &self,
        owner: &str,
        id: String,
        generation: u64,
        input: TrustInput,
        previous: Option<&ServerTrust>,
    ) -> anyhow::Result<ServerTrust> {
        if let Some(proxy) = input.configuration.proxy_id() {
            firemage_queries::upstream_proxy(self.db(), owner, proxy).await?;
        }
        let keeps_observation = previous.is_some_and(|row| {
            input.public_material_base64.is_none() && row.configuration == input.configuration
        });
        let bytes = if let Some(encoded) = &input.public_material_base64 {
            STANDARD
                .decode(encoded)
                .map_err(|_| firemage_errors::invalid!("invalid public trust encoding"))?
        } else if let Some(asset) = previous.and_then(|row| {
            row.public_material
                .iter()
                .find(|asset| asset.role == "server-trust")
        }) {
            let _assets = self.lock("file-assets").await;
            let row = firemage_queries::file_asset(self.db(), owner, &asset.asset_id).await?;
            anyhow::ensure!(
                row.sha256 == asset.sha256
                    && row.size_bytes >= 0
                    && row.size_bytes as usize <= MAX_IMPORT_BYTES,
                "stored trust material no longer matches its pinned hash"
            );
            self.assets()
                .file_asset_bytes_locked(owner, &asset.asset_id, MAX_IMPORT_BYTES as u64)
                .await?
        } else {
            Vec::new()
        };
        let validated = firemage_identity_trust::validate_trust(&input.configuration, &bytes)?;
        let pending = matches!(
            input.configuration,
            TrustConfiguration::Ssh {
                mode: SshTrustMode::Tofu,
                ..
            }
        ) && validated.fingerprints.is_empty();
        let public_material = if validated.canonical.is_empty() {
            Vec::new()
        } else {
            vec![
                self.identity_public_asset(
                    owner,
                    &id,
                    generation,
                    "server-trust",
                    validated.canonical,
                )
                .await?,
            ]
        };
        Ok(ServerTrust {
            id,
            owner_id: owner.into(),
            alias: input.alias,
            description: input.description,
            generation,
            configuration: input.configuration,
            public_material,
            fingerprints: validated.fingerprints,
            status: if pending { "pending" } else { "ready" }.into(),
            status_detail: None,
            enrolled_at: if keeps_observation {
                previous.and_then(|row| row.enrolled_at)
            } else if pending {
                None
            } else {
                Some(firemage_queries::now())
            },
            last_observed_at: previous
                .filter(|_| keeps_observation)
                .and_then(|row| row.last_observed_at),
            observed_fingerprint: previous
                .filter(|_| keeps_observation)
                .and_then(|row| row.observed_fingerprint.clone()),
            binding_count: 0,
        })
    }
}
