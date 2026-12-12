use crate::CredentialRuntime;
use firemage_wire::*;
use sha2::{Digest, Sha256};

impl CredentialRuntime {
    pub(crate) async fn credential_public(
        &self,
        owner: &str,
        materials: &[PublicMaterial],
        role: &str,
    ) -> anyhow::Result<Option<String>> {
        let Some(material) = materials.iter().find(|value| value.role == role) else {
            return Ok(None);
        };
        let _assets = self.lock("file-assets").await;
        let bytes = self
            .assets()
            .file_asset_bytes_locked(owner, &material.asset_id, MAX_IMPORT_BYTES as u64)
            .await?;
        anyhow::ensure!(
            format!("{:x}", Sha256::digest(&bytes)) == material.sha256,
            "credential public material changed"
        );
        Ok(Some(String::from_utf8(bytes)?))
    }
    pub(crate) async fn credential_ssh_policies(
        &self,
        owner: &str,
        identity: &ManagedIdentity,
        bindings: &[(String, IdentityBindingInput)],
    ) -> anyhow::Result<(
        Vec<firemage_identity_ssh::Policy>,
        std::collections::HashMap<String, u64>,
    )> {
        let public = self
            .credential_public(owner, &identity.active.public_material, "public-key")
            .await?
            .ok_or_else(|| anyhow::anyhow!("credential public key is unavailable"))?;
        let certificate = self
            .credential_public(owner, &identity.active.public_material, "certificate")
            .await?;
        let key = if let Some(certificate) = certificate {
            ssh_key::Certificate::from_openssh(&certificate)?.to_bytes()?
        } else {
            ssh_key::PublicKey::from_openssh(&public)?.to_bytes()?
        };
        let mut policies = Vec::new();
        let mut generations = std::collections::HashMap::new();
        for (id, binding) in bindings {
            let (host, users, hosts, strict) = if let Some(ssh) = &binding.ssh {
                let trust = self.ensure_ssh_server_trust(owner, &ssh.trust_id).await?;
                let TrustConfiguration::Ssh { host, .. } = &trust.configuration else {
                    anyhow::bail!("SSH trust is required");
                };
                let material = self
                    .credential_public(owner, &trust.public_material, "server-trust")
                    .await?
                    .unwrap_or_default();
                let parsed = firemage_identity_trust::validate_trust(
                    &trust.configuration,
                    material.as_bytes(),
                )?;
                firemage_errors::ensure_state!(
                    !parsed.ssh_keys.is_empty(),
                    "server trust is waiting for first verified connection"
                );
                generations.insert(trust.id, trust.generation);
                (
                    super::ssh_transport::host_alias(host),
                    ssh.remote_users.clone(),
                    parsed.ssh_keys,
                    ssh.require_host_bound,
                )
            } else {
                (String::new(), Vec::new(), Vec::new(), true)
            };
            policies.push(firemage_identity_ssh::Policy {
                identity_id: identity.id.clone(),
                binding_id: id.clone(),
                purpose: identity.purpose,
                key: key.clone(),
                certificate: identity.active.certificate.clone(),
                require_host_bound: strict,
                host,
                users,
                hosts,
            });
        }
        Ok((policies, generations))
    }
    pub(super) async fn credential_tls_targets(
        &self,
        owner: &str,
        spec: &VmSpec,
        identity: &str,
    ) -> anyhow::Result<(
        Vec<firemage_identity_tls::Target>,
        std::collections::HashMap<String, u64>,
    )> {
        let mut targets = std::collections::BTreeMap::new();
        let mut generations = std::collections::HashMap::new();
        if let Some(policy) = self.host.platform().effective_egress(owner, spec).await? {
            for rule in policy.http.iter().flat_map(|http| &http.rules) {
                let Some(client) = &rule.client_identity else {
                    continue;
                };
                if client.identity_id != identity {
                    continue;
                }
                let host = firemage_network_types::canonical_host(
                    rule.rewrite_host.as_deref().unwrap_or(&rule.host),
                );
                let port = rule.port.unwrap_or(443);
                let (roots_mode, roots_pem) = if let Some(id) = &client.server_trust_id {
                    let trust = self.server_trust(owner, id).await?;
                    let TrustConfiguration::Tls { roots_mode } = trust.configuration else {
                        anyhow::bail!("TLS server trust is required");
                    };
                    generations.insert(trust.id, trust.generation);
                    (
                        roots_mode,
                        self.credential_public(owner, &trust.public_material, "server-trust")
                            .await?
                            .unwrap_or_default(),
                    )
                } else {
                    (TlsRootsMode::SystemAndProvided, String::new())
                };
                let id = tls_target_id(&host, port, client.server_trust_id.as_deref());
                let host = if host.contains(':') {
                    format!("[{host}]")
                } else {
                    host
                };
                targets.insert(
                    id.clone(),
                    firemage_identity_tls::Target {
                        id,
                        origin: format!("https://{host}:{port}/"),
                        roots_mode,
                        roots_pem,
                    },
                );
            }
        }
        firemage_errors::ensure_state!(
            !targets.is_empty(),
            "grant this HTTPS credential in an egress rule before activating it"
        );
        Ok((targets.into_values().collect(), generations))
    }
}
pub(super) fn tls_target_id(host: &str, port: u16, trust: Option<&str>) -> String {
    let host = firemage_network_types::canonical_host(host);
    format!(
        "{:x}",
        Sha256::digest(format!("{host}\0{port}\0{}", trust.unwrap_or_default()).as_bytes())
    )
}
pub(super) fn tls_configuration_hash(
    policy: &Option<EgressPolicy>,
    identity: &str,
) -> anyhow::Result<String> {
    let targets = policy
        .iter()
        .flat_map(|policy| policy.http.iter())
        .flat_map(|http| &http.rules)
        .filter_map(|rule| {
            let client = rule.client_identity.as_ref()?;
            (client.identity_id == identity).then(|| {
                tls_target_id(
                    &rule.upstream_host(&firemage_network_types::canonical_host(&rule.host)),
                    rule.port.unwrap_or(443),
                    client.server_trust_id.as_deref(),
                )
            })
        })
        .collect::<std::collections::BTreeSet<_>>();
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&targets)?)
    ))
}
