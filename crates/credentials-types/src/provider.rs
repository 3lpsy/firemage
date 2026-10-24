use serde::{Deserialize, Serialize};

/// References only. These definitions never contain resolved credential values.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ProviderSource {
    VaultKv(crate::VaultProvider),
    StoredAws {
        access_key_secret: String,
        secret_key_secret: String,
        #[serde(default)]
        session_token_secret: Option<String>,
    },
    Ec2ImdsV2 {
        profile: String,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderCapability {
    AwsCredentials,
    SecretValue,
}

impl ProviderSource {
    pub fn capability(&self) -> ProviderCapability {
        match self {
            Self::VaultKv(_) => ProviderCapability::SecretValue,
            Self::StoredAws { .. } | Self::Ec2ImdsV2 { .. } => ProviderCapability::AwsCredentials,
        }
    }

    pub fn secret_names(&self) -> Vec<&str> {
        match self {
            Self::StoredAws {
                access_key_secret,
                secret_key_secret,
                session_token_secret,
            } => {
                let mut names = vec![access_key_secret.as_str(), secret_key_secret.as_str()];
                names.extend(session_token_secret.as_deref());
                names
            }
            Self::Ec2ImdsV2 { .. } => vec![],
            Self::VaultKv(provider) => std::iter::once(provider.token_secret.as_str())
                .chain(provider.ca_secret.as_deref())
                .collect(),
        }
    }

    pub fn is_aws_provider(&self) -> bool {
        self.capability() == ProviderCapability::AwsCredentials
    }

    pub fn ensure_valid(&self) -> Result<(), String> {
        if let Self::VaultKv(provider) = self {
            return provider.ensure_valid();
        }
        let names = match self {
            Self::Ec2ImdsV2 { profile } => vec![profile.as_str()],
            _ => self.secret_names(),
        };
        if names.iter().any(|name| {
            name.is_empty()
                || name.len() > 128
                || !name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        }) {
            return Err("invalid credential provider reference".into());
        }
        Ok(())
    }
}

/// Only trusted host configuration may construct or authorize metadata profiles.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetadataProfile {
    #[serde(default = "direct_connection")]
    pub connection: firemage_outbound_types::OutboundConnection,
    #[serde(default = "default_endpoint")]
    pub endpoint: String,
    #[serde(default)]
    pub allow_loopback: bool,
}

fn default_endpoint() -> String {
    "http://169.254.169.254".into()
}
impl Default for MetadataProfile {
    fn default() -> Self {
        Self {
            connection: direct_connection(),
            endpoint: default_endpoint(),
            allow_loopback: false,
        }
    }
}
impl MetadataProfile {
    pub fn ensure_valid(&self) -> Result<(), String> {
        self.connection
            .validate()
            .map_err(|error| error.to_string())?;
        let url = url::Url::parse(&self.endpoint).map_err(|_| "invalid metadata endpoint")?;
        let permitted = match url.host() {
            Some(url::Host::Ipv4(ip)) => {
                ip.octets() == [169, 254, 169, 254] || self.allow_loopback && ip.is_loopback()
            }
            Some(url::Host::Ipv6(ip)) => {
                ip.to_string() == "fd00:ec2::254" || self.allow_loopback && ip.is_loopback()
            }
            _ => false,
        };
        if !permitted
            || url.scheme() != "http"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.path() != "/"
            || (!self.allow_loopback && url.port().is_some_and(|p| p != 80))
        {
            return Err("metadata endpoint must be an authorized literal metadata address".into());
        }
        Ok(())
    }
}

fn direct_connection() -> firemage_outbound_types::OutboundConnection {
    firemage_outbound_types::OutboundConnection {
        route: firemage_outbound_types::OutboundRoute::Direct,
        dns: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn metadata_does_not_admit_urls_or_dns_from_guests() {
        for endpoint in [
            "http://example.com",
            "http://127.0.0.1",
            "http://169.254.169.254/evil",
            "http://169.254.169.254@evil.test",
            "https://169.254.169.254",
        ] {
            assert!(
                MetadataProfile {
                    connection: firemage_outbound_types::OutboundConnection {
                        route: firemage_outbound_types::OutboundRoute::Direct,
                        dns: None
                    },
                    endpoint: endpoint.into(),
                    allow_loopback: false
                }
                .ensure_valid()
                .is_err()
            );
        }
        assert!(MetadataProfile::default().ensure_valid().is_ok());
    }
}
