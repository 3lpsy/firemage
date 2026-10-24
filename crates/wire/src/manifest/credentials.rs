use crate::{IdentityBindingInput, IdentityPurpose, TrustInput};
use serde::{Deserialize, Serialize};

/// Protected material is provisioned separately; manifests pin the expected public key.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestIdentity {
    pub alias: String,
    pub purpose: IdentityPurpose,
    pub fingerprint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestServerTrust {
    pub input: TrustInput,
    pub fingerprints: Vec<String>,
}

/// Credential and trust references in bindings are aliases, resolved before publication.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestIdentityBindings {
    pub vm: String,
    pub bindings: Vec<IdentityBindingInput>,
}

const PLACEHOLDER_ID: &str = "00000000-0000-4000-8000-000000000001";

impl super::ManifestDocument {
    pub(super) fn ensure_credentials(&self) -> anyhow::Result<()> {
        use std::collections::BTreeSet;
        let mut keys = BTreeSet::new();
        for identity in &self.identities {
            crate::ensure_identity_alias(&identity.alias)?;
            anyhow::ensure!(keys.insert(&identity.alias), "duplicate credential alias");
            crate::ensure_identity_text(&identity.fingerprint, 256, "fingerprint")?;
            anyhow::ensure!(
                !identity.fingerprint.is_empty(),
                "credential reference needs a fingerprint"
            );
        }
        let mut trusts = BTreeSet::new();
        for trust in &self.server_trust {
            anyhow::ensure!(
                trusts.insert(&trust.input.alias),
                "duplicate server trust alias"
            );
            let mut input = trust.input.clone();
            if let Some(proxy) = input.configuration.proxy_id_mut() {
                crate::ensure_asset_alias(proxy)?;
                *proxy = PLACEHOLDER_ID.into();
            }
            input.validate()?;
            anyhow::ensure!(
                trust.fingerprints.len() <= 256,
                "too many server trust fingerprints"
            );
            for fingerprint in &trust.fingerprints {
                crate::ensure_identity_text(fingerprint, 256, "fingerprint")?;
            }
        }
        for vm in &self.vms {
            anyhow::ensure!(
                !vm.config.vm.egress.as_ref().is_some_and(|policy| policy
                    .http
                    .iter()
                    .flat_map(|http| &http.rules)
                    .any(|rule| rule.client_identity.is_some()
                        || rule
                            .signing
                            .as_ref()
                            .is_some_and(|signing| signing.provider_reference().is_some()))),
                "VM {:?}: managed client credentials and signing providers require a named egress policy in [[egress]], not an inline policy",
                vm.config.vm.name
            );
        }
        let mut vms = BTreeSet::new();
        for entry in &self.identity_bindings {
            anyhow::ensure!(vms.insert(&entry.vm), "duplicate VM credential bindings");
            anyhow::ensure!(
                self.vms.iter().any(|vm| vm.config.vm.name == entry.vm),
                "credential bindings name an undeclared VM"
            );
            anyhow::ensure!(
                entry.bindings.len() <= 32,
                "a VM can have at most 32 credential bindings"
            );
            let mut aliases = BTreeSet::new();
            for binding in &entry.bindings {
                anyhow::ensure!(
                    aliases.insert(&binding.alias),
                    "duplicate credential routing alias"
                );
                let identity = self
                    .identities
                    .iter()
                    .find(|identity| identity.alias == binding.identity_id)
                    .ok_or_else(|| {
                        anyhow::anyhow!("binding references an undeclared credential")
                    })?;
                anyhow::ensure!(
                    identity.purpose == binding.purpose,
                    "credential purpose does not match binding"
                );
                let mut resolved = binding.clone();
                resolved.identity_id = PLACEHOLDER_ID.into();
                if let Some(ssh) = &mut resolved.ssh {
                    let trust = self
                        .server_trust
                        .iter()
                        .find(|trust| trust.input.alias == ssh.trust_id)
                        .ok_or_else(|| {
                            anyhow::anyhow!("binding references undeclared server trust")
                        })?;
                    anyhow::ensure!(
                        matches!(
                            trust.input.configuration,
                            crate::TrustConfiguration::Ssh { .. }
                        ),
                        "SSH binding requires SSH trust"
                    );
                    ssh.trust_id = PLACEHOLDER_ID.into();
                }
                resolved.validate()?;
            }
        }
        Ok(())
    }

    pub(super) fn ensure_policy_credentials(
        &self,
        policy: &crate::EgressPolicy,
    ) -> anyhow::Result<()> {
        let mut resolved = policy.clone();
        for selection in resolved
            .http
            .iter_mut()
            .flat_map(|http| &mut http.rules)
            .filter_map(|rule| rule.client_identity.as_mut())
        {
            let identity = self
                .identities
                .iter()
                .find(|identity| identity.alias == selection.identity_id)
                .ok_or_else(|| {
                    anyhow::anyhow!("egress policy references an undeclared credential")
                })?;
            anyhow::ensure!(
                identity.purpose == IdentityPurpose::HttpsClient,
                "egress requires an HTTPS client credential"
            );
            selection.identity_id = PLACEHOLDER_ID.into();
            if let Some(reference) = &mut selection.server_trust_id {
                let trust = self
                    .server_trust
                    .iter()
                    .find(|trust| trust.input.alias == *reference)
                    .ok_or_else(|| {
                        anyhow::anyhow!("egress policy references undeclared server trust")
                    })?;
                anyhow::ensure!(
                    matches!(
                        trust.input.configuration,
                        crate::TrustConfiguration::Tls { .. }
                    ),
                    "HTTPS requires TLS trust"
                );
                *reference = PLACEHOLDER_ID.into();
            }
        }
        resolved.validate()
    }
}
