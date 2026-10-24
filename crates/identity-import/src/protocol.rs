use firemage_managed_identity_types::{CertificateInfo, IdentityPurpose, KeyAlgorithm, UnlockMode};
use firemage_redact::Secret;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportRequest {
    #[serde(default)]
    pub replace_certificate: bool,
    pub purpose: IdentityPurpose,
    pub unlock_mode: UnlockMode,
    pub private_key_base64: Option<Secret<String>>,
    pub passphrase: Secret<String>,
    pub certificate_base64: Option<String>,
    pub generate: Option<KeyAlgorithm>,
    pub csr_subject: Option<String>,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct ImportResponse {
    pub canonical_key_base64: Secret<String>,
    pub public_key: String,
    pub public_certificate: Option<String>,
    pub public_csr: Option<String>,
    pub algorithm: String,
    pub fingerprint: String,
    pub public_key_digest: String,
    pub encrypted: bool,
    pub certificate: Option<CertificateInfo>,
}
impl Drop for ImportRequest {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        let mut passphrase = std::mem::take(&mut self.passphrase).into_inner();
        passphrase.zeroize();
        if let Some(value) = self.private_key_base64.take() {
            let mut value = value.into_inner();
            value.zeroize();
        }
    }
}
impl Drop for ImportResponse {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        let mut key = std::mem::take(&mut self.canonical_key_base64).into_inner();
        key.zeroize();
    }
}
