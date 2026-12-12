use crate::CredentialRuntime;
use firemage_wire::*;
use std::time::{Duration, Instant};

impl CredentialRuntime {
    // Probe under a per-trust lock; only publication holds the credential catalog lock.
    pub(crate) async fn ensure_ssh_server_trust(
        &self,
        owner: &str,
        id: &str,
    ) -> anyhow::Result<ServerTrust> {
        let _enrollment = self
            .lock(&format!("credential-trust-enrollment:{id}"))
            .await;
        self.host.ensure_resource_owner(owner).await?;
        let mut trust = self.server_trust(owner, id).await?;
        let TrustConfiguration::Ssh {
            host, port, mode, ..
        } = &trust.configuration
        else {
            return Err(firemage_errors::invalid!(
                "SSH authentication requires SSH server trust"
            ));
        };
        if !trust.fingerprints.is_empty() {
            return Ok(trust);
        }
        firemage_errors::ensure_valid!(
            *mode == SshTrustMode::Tofu,
            "import the SSH server public key before granting access"
        );
        let route_revision = self
            .credential_ssh_route_revision(owner, &trust.configuration)
            .await?;
        let started = Instant::now();
        let observed = tokio::time::timeout(Duration::from_secs(15), async {
            let stream = self
                .connect_credential_ssh(owner, &trust.configuration)
                .await?;
            firemage_identity_trust::probe_host_key(stream).await
        })
        .await
        .map_err(|_| {
            firemage_errors::unavailable!("SSH server trust enrollment timed out after 15 seconds")
        })??;
        let host = host.trim_matches(['[', ']']);
        let endpoint = if *port == 22 {
            host.to_owned()
        } else {
            format!("[{host}]:{port}")
        };
        let material = format!("{endpoint} {observed}\n");
        let validated =
            firemage_identity_trust::validate_trust(&trust.configuration, material.as_bytes())?;
        let _catalog = self.lock("managed-identities").await;
        self.host.ensure_resource_owner(owner).await?;
        let current = self.server_trust(owner, id).await?;
        if current.generation != trust.generation || current.configuration != trust.configuration {
            return Err(firemage_queries::CatalogRevisionConflict.into());
        }
        firemage_errors::ensure_state!(
            route_revision
                == self
                    .credential_ssh_route_revision(owner, &trust.configuration)
                    .await?,
            "SSH proxy changed during first-use enrollment; retry with the current route"
        );
        let previous_generation = trust.generation;
        trust.generation = previous_generation
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("trust generation exhausted"))?;
        let asset = self
            .identity_public_asset(
                owner,
                id,
                trust.generation,
                "server-trust",
                validated.canonical,
            )
            .await?;
        trust.public_material = vec![asset];
        trust.fingerprints = validated.fingerprints;
        trust.observed_fingerprint = trust.fingerprints.first().cloned();
        trust.enrolled_at = Some(firemage_queries::now());
        trust.last_observed_at = trust.enrolled_at;
        trust.status = "ready".into();
        trust.status_detail = None;
        let event = IdentityEvent {
            id: uuid::Uuid::new_v4().to_string(),
            occurred_at: firemage_queries::now(),
            identity_id: None,
            identity_alias: None,
            vm_id: None,
            run_id: None,
            actor_id: Some(owner.into()),
            purpose: Some(IdentityPurpose::SshAuth),
            generation: trust.generation,
            action: "trust-enrollment".into(),
            outcome: "allowed".into(),
            reason: "first-use".into(),
            message: format!(
                "Enrolled SSH server trust {} at {endpoint} after verifying its key exchange; route {}.",
                trust.alias,
                match trust.configuration.proxy_id() {
                    Some(id) => format!("{id} revision {}", route_revision.unwrap_or_default()),
                    None => "Direct".into(),
                }
            ),
            fingerprint: None,
            remote_user: None,
            host_fingerprint: trust.observed_fingerprint.clone(),
            require_host_bound: None,
            destination_verified: true,
            duration_ms: started.elapsed().as_millis() as u64,
            repeated: 1,
        };
        let result = {
            let _assets = self.lock("file-assets").await;
            firemage_queries::publish_server_trust_with_event(
                self.db(),
                owner,
                previous_generation,
                &trust,
                Some(&event),
            )
            .await
        };
        if let Err(error) = result {
            self.remove_unpublished_identity_assets(owner, &trust.public_material)
                .await;
            return Err(error);
        }
        tracing::info!(trust = id, owner, host_fingerprint = ?trust.observed_fingerprint, "SSH server trust enrolled");
        Ok(trust)
    }
}
