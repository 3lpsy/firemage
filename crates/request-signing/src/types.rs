use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum ValueSource {
    Literal(String),
    Secret {
        secret: String,
        #[serde(default)]
        prefix: String,
    },
}
/// Literals are injected header values and signing keys; only secret names print. This
/// guards `SigningConfig`, `HttpRule.headers` and `UpstreamProxy` too.
impl std::fmt::Debug for ValueSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Literal(_) => f.write_str("Literal(<redacted>)"),
            Self::Secret { secret, prefix } => f
                .debug_struct("Secret")
                .field("secret", secret)
                .field("prefix", prefix)
                .finish(),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SigningConfig {
    AwsProvider {
        region: String,
        service: String,
        provider: String,
    },
    AwsSigv4 {
        region: String,
        service: String,
        access_key: ValueSource,
        secret_key: ValueSource,
        #[serde(default)]
        session_token: Option<ValueSource>,
    },
    HmacSha256 {
        key: ValueSource,
        header: String,
        #[serde(default)]
        prefix: String,
    },
}
impl ValueSource {
    pub fn secret_name(&self) -> Option<&str> {
        match self {
            Self::Literal(_) => None,
            Self::Secret { secret, .. } => Some(secret),
        }
    }
}
impl SigningConfig {
    pub fn sources(&self) -> Vec<&ValueSource> {
        match self {
            Self::AwsProvider { .. } => Vec::new(),
            Self::AwsSigv4 {
                access_key,
                secret_key,
                session_token,
                ..
            } => {
                let mut sources = vec![access_key, secret_key];
                sources.extend(session_token.as_ref());
                sources
            }
            Self::HmacSha256 { key, .. } => vec![key],
        }
    }
    /// `sources` for rewriting secret names (client templates).
    pub fn sources_mut(&mut self) -> Vec<&mut ValueSource> {
        match self {
            Self::AwsProvider { .. } => Vec::new(),
            Self::AwsSigv4 {
                access_key,
                secret_key,
                session_token,
                ..
            } => {
                let mut sources = vec![access_key, secret_key];
                sources.extend(session_token.as_mut());
                sources
            }
            Self::HmacSha256 { key, .. } => vec![key],
        }
    }
}

impl SigningConfig {
    pub fn provider_reference(&self) -> Option<&str> {
        match self {
            Self::AwsProvider { provider, .. } => Some(provider),
            _ => None,
        }
    }
    pub fn provider_reference_mut(&mut self) -> Option<&mut String> {
        match self {
            Self::AwsProvider { provider, .. } => Some(provider),
            _ => None,
        }
    }
}
