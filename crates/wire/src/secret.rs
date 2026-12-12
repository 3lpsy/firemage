pub use firemage_credentials_types::{SecretSource, VaultKvEngine, VaultKvSource, VaultProvider};
use serde::{Deserialize, Serialize};

/// Largest secret value the vault stores, in bytes.
pub const SECRET_VALUE_MAX_BYTES: usize = 65536;

/// A storable secret value: 1-65536 bytes without NUL.
pub fn ensure_secret_value(value: &str) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(
        !value.is_empty() && value.len() <= SECRET_VALUE_MAX_BYTES && !value.contains('\0'),
        "secret must contain 1-{SECRET_VALUE_MAX_BYTES} bytes without NUL"
    );
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretMetadata {
    pub name: String,
    pub updated_at: i64,
    pub revision: u64,
    pub source: SecretSource,
    pub check: SecretCheck,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PutSecret {
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretSourceUpdate {
    pub revision: Option<u64>,
    pub source: VaultKvSource,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretCheckStatus {
    Configured,
    Available,
    Unavailable,
    #[default]
    NotChecked,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretCheck {
    pub status: SecretCheckStatus,
    pub checked_at: Option<i64>,
    pub reason: Option<String>,
}
