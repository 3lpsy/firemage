use firemage_managed_identity_types::TlsRootsMode;
use firemage_redact::Secret;
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Initialization {
    pub key: KeyLoad,
    pub system_roots_pem: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyLoad {
    pub private_key_pem: Secret<String>,
    pub certificate_pem: String,
    pub targets: Vec<Target>,
}
impl Drop for KeyLoad {
    fn drop(&mut self) {
        let mut key = std::mem::take(&mut self.private_key_pem).into_inner();
        key.zeroize();
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub id: String,
    pub origin: String,
    pub roots_mode: TlsRootsMode,
    pub roots_pem: String,
}
impl Target {
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.id.len() == 64 && self.id.bytes().all(|value| value.is_ascii_hexdigit()),
            "invalid credential target identifier"
        );
        let origin = url::Url::parse(&self.origin)?;
        anyhow::ensure!(
            origin.scheme() == "https"
                && origin.host_str().is_some()
                && origin.username().is_empty()
                && origin.password().is_none()
                && origin.path() == "/"
                && origin.query().is_none()
                && origin.fragment().is_none(),
            "mTLS requires an exact HTTPS origin"
        );
        anyhow::ensure!(
            self.roots_pem.len() <= 1024 * 1024,
            "TLS roots exceed 1 MiB"
        );
        Ok(())
    }
}
impl KeyLoad {
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.private_key_pem.expose().len() <= 65536
                && !self.private_key_pem.expose().is_empty(),
            "TLS private material exceeds its limit"
        );
        anyhow::ensure!(
            self.certificate_pem.len() <= 1024 * 1024 && !self.certificate_pem.is_empty(),
            "TLS certificate material exceeds its limit"
        );
        anyhow::ensure!(
            !self.targets.is_empty() && self.targets.len() <= 64,
            "TLS worker requires 1 to 64 approved origins"
        );
        let mut ids = std::collections::HashSet::new();
        for target in &self.targets {
            target.validate()?;
            anyhow::ensure!(ids.insert(&target.id), "duplicate TLS target identifier");
        }
        Ok(())
    }
}
