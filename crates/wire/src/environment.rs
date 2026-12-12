use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged, deny_unknown_fields)]
pub enum EnvironmentValue {
    Plain(String),
    Secret { secret: String },
}

/// Plain values are VM configuration that may hold credentials; only secret names print.
impl std::fmt::Debug for EnvironmentValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Plain(_) => f
                .debug_tuple("Plain")
                .field(&firemage_redact::Redacted)
                .finish(),
            Self::Secret { secret } => f.debug_struct("Secret").field("secret", secret).finish(),
        }
    }
}
pub fn validate_environment(values: &BTreeMap<String, EnvironmentValue>) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(
        values.len() <= 256,
        "at most 256 environment variables are allowed"
    );
    for (name, value) in values {
        firemage_errors::ensure_valid!(
            !name.is_empty()
                && name.len() <= 128
                && name.bytes().enumerate().all(|(i, b)| b == b'_'
                    || b.is_ascii_alphabetic()
                    || (i > 0 && b.is_ascii_digit())),
            "invalid environment variable name"
        );
        match value {
            EnvironmentValue::Plain(value) => firemage_errors::ensure_valid!(
                value.len() <= 65536 && !value.contains('\0'),
                "invalid environment variable value"
            ),
            EnvironmentValue::Secret { secret } => crate::ensure_name(secret)?,
        }
    }
    Ok(())
}
