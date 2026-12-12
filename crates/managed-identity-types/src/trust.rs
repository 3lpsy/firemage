use crate::{
    PublicMaterial, ensure_identity_alias, ensure_identity_endpoint, ensure_identity_text,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SshTrustMode {
    #[default]
    Preapproved,
    Tofu,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TlsRootsMode {
    #[default]
    SystemAndProvided,
    ProvidedOnly,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TrustConfiguration {
    Ssh {
        host: String,
        port: u16,
        mode: SshTrustMode,
        #[serde(default)]
        upstream_proxy_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection: Option<firemage_outbound_types::OutboundConnection>,
    },
    Tls {
        roots_mode: TlsRootsMode,
    },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustInput {
    pub alias: String,
    #[serde(default)]
    pub description: String,
    pub configuration: TrustConfiguration,
    #[serde(default)]
    pub public_material_base64: Option<String>,
}
impl TrustInput {
    pub fn validate(&self) -> anyhow::Result<()> {
        ensure_identity_alias(&self.alias)?;
        ensure_identity_text(&self.description, 2048, "description")?;
        if let TrustConfiguration::Ssh {
            host,
            port,
            upstream_proxy_id,
            connection,
            ..
        } = &self.configuration
        {
            ensure_identity_endpoint(host, *port)?;
            if let Some(connection) = connection {
                connection.validate()?;
                firemage_errors::ensure_valid!(
                    upstream_proxy_id.is_none(),
                    "choose connection or legacy upstream_proxy_id"
                );
            }
            if let Some(id) = upstream_proxy_id {
                crate::ensure_identity_id(id)?;
            }
        }
        firemage_errors::ensure_valid!(
            self.public_material_base64
                .as_ref()
                .is_none_or(|value| value.len() <= crate::MAX_INTERNAL_MATERIAL_BYTES),
            "trust material exceeds 1 MiB"
        );
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerTrust {
    pub id: String,
    pub owner_id: String,
    pub alias: String,
    pub description: String,
    pub generation: u64,
    pub configuration: TrustConfiguration,
    pub public_material: Vec<PublicMaterial>,
    pub fingerprints: Vec<String>,
    pub status: String,
    pub status_detail: Option<String>,
    pub enrolled_at: Option<i64>,
    pub last_observed_at: Option<i64>,
    pub observed_fingerprint: Option<String>,
    pub binding_count: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustUpdate {
    pub generation: u64,
    pub input: TrustInput,
    pub expected_fingerprints: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpsClientIdentity {
    pub identity_id: String,
    #[serde(default)]
    pub server_trust_id: Option<String>,
}

impl TrustConfiguration {
    pub fn proxy_id_mut(&mut self) -> Option<&mut String> {
        match self {
            Self::Ssh {
                connection: Some(connection),
                ..
            } => match &mut connection.route {
                firemage_outbound_types::OutboundRoute::Proxy { proxy } => Some(proxy),
                firemage_outbound_types::OutboundRoute::Direct => None,
            },
            Self::Ssh {
                upstream_proxy_id, ..
            } => upstream_proxy_id.as_mut(),
            _ => None,
        }
    }

    pub fn proxy_id(&self) -> Option<&str> {
        match self {
            Self::Ssh {
                connection: Some(connection),
                ..
            } => match &connection.route {
                firemage_outbound_types::OutboundRoute::Proxy { proxy } => Some(proxy),
                firemage_outbound_types::OutboundRoute::Direct => None,
            },
            Self::Ssh {
                upstream_proxy_id, ..
            } => upstream_proxy_id.as_deref(),
            _ => None,
        }
    }
}
