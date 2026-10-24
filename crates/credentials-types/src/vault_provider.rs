use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VaultProvider {
    pub address: String,
    pub token_secret: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca_secret: Option<String>,
    pub connection: firemage_outbound_types::OutboundConnection,
    #[serde(default = "default_cache_ttl")]
    pub cache_ttl_seconds: u16,
}

fn default_cache_ttl() -> u16 {
    60
}

impl VaultProvider {
    pub fn ensure_valid(&self) -> Result<(), String> {
        let url = url::Url::parse(&self.address).map_err(|_| "invalid Vault address")?;
        if url.scheme() != "https"
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.path() != "/"
        {
            return Err(
                "Vault address must be an HTTPS origin without credentials, query or fragment"
                    .into(),
            );
        }
        for name in std::iter::once(&self.token_secret).chain(self.ca_secret.iter()) {
            if name.is_empty()
                || name.len() > 128
                || !name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
            {
                return Err("invalid Vault credential Secret reference".into());
            }
        }
        if self.namespace.as_ref().is_some_and(|namespace| {
            namespace.is_empty()
                || namespace.len() > 512
                || namespace.bytes().any(|byte| !(32..=126).contains(&byte))
        }) {
            return Err("Vault namespace must contain 1-512 printable ASCII bytes".into());
        }
        if self.cache_ttl_seconds > 300 {
            return Err("Vault cache lifetime must be 0-300 seconds".into());
        }
        self.connection
            .validate()
            .map_err(|error| error.to_string())?;
        Ok(())
    }
}
