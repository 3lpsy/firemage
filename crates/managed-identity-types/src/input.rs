use crate::{
    IdentityPurpose, UnlockMode, ensure_identity_alias, ensure_identity_id, ensure_identity_text,
};
use firemage_redact::Secret;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityImport {
    pub alias: String,
    #[serde(default)]
    pub description: String,
    pub purpose: IdentityPurpose,
    #[serde(default)]
    pub unlock_mode: UnlockMode,
    pub source: IdentityImportSource,
    #[serde(default)]
    pub passphrase: Option<Secret<String>>,
    #[serde(default)]
    pub certificate_base64: Option<String>,
    #[serde(default)]
    pub certificate_asset_id: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum IdentityImportSource {
    Upload {
        private_key_base64: Secret<String>,
    },
    Secret {
        name: String,
    },
    Generate {
        algorithm: KeyAlgorithm,
        #[serde(default)]
        csr_subject: Option<String>,
    },
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyAlgorithm {
    #[default]
    Ed25519,
    Rsa3072,
    Rsa4096,
    EcdsaP256,
    EcdsaP384,
    EcdsaP521,
}
impl IdentityImport {
    pub fn validate(&self) -> anyhow::Result<()> {
        ensure_identity_alias(&self.alias)?;
        ensure_identity_text(&self.description, 2048, "description")?;
        if let Some(passphrase) = &self.passphrase {
            firemage_errors::ensure_valid!(
                passphrase.expose().len() <= 1024 && !passphrase.expose().contains('\0'),
                "passphrase exceeds 1024 bytes or contains a NUL byte"
            );
        }
        if let Some(certificate) = &self.certificate_base64 {
            firemage_errors::ensure_valid!(
                certificate.len() <= crate::MAX_INTERNAL_MATERIAL_BYTES,
                "certificate bundle exceeds 1 MiB"
            );
        }
        firemage_errors::ensure_valid!(
            self.certificate_base64.is_none() || self.certificate_asset_id.is_none(),
            "choose an uploaded certificate or an existing asset, not both"
        );
        if let Some(id) = &self.certificate_asset_id {
            ensure_identity_id(id)?;
        }
        match &self.source {
            IdentityImportSource::Upload { private_key_base64 } => firemage_errors::ensure_valid!(
                !private_key_base64.expose().is_empty()
                    && private_key_base64.expose().len() <= crate::MAX_INTERNAL_MATERIAL_BYTES,
                "key upload must contain at most 1 MiB"
            ),
            IdentityImportSource::Secret { name } => ensure_identity_text(name, 64, "secret name")?,
            IdentityImportSource::Generate { .. } => firemage_errors::ensure_valid!(
                self.unlock_mode == UnlockMode::Managed,
                "manual unlock requires an encrypted key import"
            ),
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityRotate {
    pub generation: u64,
    pub material: IdentityImport,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityUpdate {
    pub generation: u64,
    pub alias: String,
    pub description: String,
    pub enabled: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityUnlock {
    pub passphrase: Secret<String>,
    pub vm_ids: Vec<String>,
    #[serde(default)]
    pub lifetime_seconds: Option<u64>,
}
impl IdentityUnlock {
    pub fn validate(&self) -> anyhow::Result<()> {
        firemage_errors::ensure_valid!(
            !self.vm_ids.is_empty() && self.vm_ids.len() <= 128,
            "select 1 to 128 VMs to unlock"
        );
        for id in &self.vm_ids {
            ensure_identity_id(id)?;
        }
        firemage_errors::ensure_valid!(
            self.passphrase.expose().len() <= 1024 && !self.passphrase.expose().contains('\0'),
            "invalid passphrase length"
        );
        firemage_errors::ensure_valid!(
            self.lifetime_seconds
                .is_none_or(|value| (60..=86400).contains(&value)),
            "unlock lifetime must be 60 to 86400 seconds"
        );
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityCheck {
    pub vm_id: String,
    pub binding_alias: String,
    #[serde(default)]
    pub authenticate: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IdentityCheckResult {
    pub outcome: String,
    pub message: String,
    pub host_bound_supported: Option<bool>,
    pub client_certificate_presented: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IdentityImportPreview {
    pub algorithm: String,
    pub fingerprint: String,
    pub certificate: Option<crate::CertificateInfo>,
    pub encrypted: bool,
    pub warnings: Vec<String>,
    pub remaining_generic_references: Vec<String>,
    pub public_csr: Option<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityLock {
    #[serde(default)]
    pub vm_ids: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentityUsage {
    pub vm_id: String,
    pub vm_name: String,
    pub binding: crate::IdentityBinding,
    pub same_key_opt_out: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityCertificateUpdate {
    pub generation: u64,
    #[serde(default)]
    pub certificate_base64: Option<String>,
    #[serde(default)]
    pub certificate_asset_id: Option<String>,
    #[serde(default)]
    pub passphrase: Option<Secret<String>>,
}
impl IdentityCertificateUpdate {
    pub fn validate(&self) -> anyhow::Result<()> {
        firemage_errors::ensure_valid!(
            self.generation > 0 && self.generation < i64::MAX as u64,
            "invalid credential generation"
        );
        firemage_errors::ensure_valid!(
            self.certificate_base64.is_some() != self.certificate_asset_id.is_some(),
            "select exactly one certificate upload or asset"
        );
        if let Some(id) = &self.certificate_asset_id {
            ensure_identity_id(id)?;
        }
        if let Some(certificate) = &self.certificate_base64 {
            firemage_errors::ensure_valid!(
                !certificate.is_empty() && certificate.len() <= crate::MAX_INTERNAL_MATERIAL_BYTES,
                "certificate bundle must contain at most 1 MiB"
            );
        }
        if let Some(passphrase) = &self.passphrase {
            firemage_errors::ensure_valid!(
                passphrase.expose().len() <= 1024 && !passphrase.expose().contains('\0'),
                "invalid passphrase length"
            );
        }
        Ok(())
    }
}
