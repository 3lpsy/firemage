use crate::CredentialRuntime;
use firemage_wire::{EgressPolicy, IdentityPurpose, ServerTrust, TrustConfiguration, VmSpec};

impl CredentialRuntime {
    pub(crate) async fn ensure_identity_egress_unreferenced(
        &self,
        owner: &str,
        id: &str,
    ) -> anyhow::Result<()> {
        firemage_errors::ensure_state!(
            self.credential_egress_references(owner, id, false)
                .await?
                .is_empty(),
            "credential is referenced by an egress policy; remove its client certificate rules first"
        );
        Ok(())
    }
    pub(crate) async fn ensure_trust_egress_unreferenced(
        &self,
        owner: &str,
        id: &str,
    ) -> anyhow::Result<()> {
        firemage_errors::ensure_state!(
            self.credential_egress_references(owner, id, true)
                .await?
                .is_empty(),
            "server trust is referenced by an egress policy; remove its client certificate rules first"
        );
        Ok(())
    }
    pub(crate) async fn credential_egress_references(
        &self,
        owner: &str,
        id: &str,
        trust: bool,
    ) -> anyhow::Result<Vec<String>> {
        firemage_wire::ensure_asset_id(id)?;
        let mut references = Vec::new();
        for row in firemage_queries::egress_policies(self.db(), Some(owner)).await? {
            let policy: EgressPolicy = serde_json::from_str(&row.spec)?;
            if is_reference(&policy, id, trust) {
                references.push(format!("egress policy {}", row.alias));
            }
        }
        for vm in firemage_queries::vms(self.db(), Some(owner)).await? {
            let spec: VmSpec = serde_json::from_str(&vm.spec)?;
            if spec
                .egress
                .as_ref()
                .is_some_and(|policy| is_reference(policy, id, trust))
            {
                references.push(format!("VM {}", vm.name));
            }
        }
        Ok(references)
    }
    pub async fn ensure_egress_credentials(
        &self,
        owner: &str,
        policy: &EgressPolicy,
    ) -> anyhow::Result<()> {
        for provider in policy.provider_references() {
            let row = firemage_queries::credential_provider(self.db(), owner, provider).await?;
            let source: firemage_wire::ProviderSource = serde_json::from_str(&row.spec)?;
            firemage_errors::ensure_valid!(
                source.is_aws_provider(),
                "egress signing requires an AWS credential provider"
            );
            self.host.validate_provider_source(owner, &source).await?;
        }
        for identity in policy
            .http
            .iter()
            .flat_map(|http| &http.rules)
            .filter_map(|rule| rule.client_identity.as_ref())
        {
            let row =
                firemage_queries::managed_identity(self.db(), owner, &identity.identity_id).await?;
            firemage_errors::ensure_valid!(
                row.purpose == IdentityPurpose::HttpsClient.as_str(),
                "HTTP client authentication requires an HTTPS client credential"
            );
            if let Some(id) = &identity.server_trust_id {
                let row = firemage_queries::server_trust(self.db(), owner, id).await?;
                let trust: ServerTrust = serde_json::from_str(&row.spec)?;
                firemage_errors::ensure_valid!(
                    matches!(trust.configuration, TrustConfiguration::Tls { .. }),
                    "HTTPS client authentication requires TLS server trust"
                );
            }
        }
        Ok(())
    }
}
fn is_reference(policy: &EgressPolicy, id: &str, trust: bool) -> bool {
    policy
        .http
        .iter()
        .flat_map(|http| &http.rules)
        .filter_map(|rule| rule.client_identity.as_ref())
        .any(|identity| {
            if trust {
                identity.server_trust_id.as_deref() == Some(id)
            } else {
                identity.identity_id == id
            }
        })
}
