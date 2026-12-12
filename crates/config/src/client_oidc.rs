use serde::{Deserialize, Serialize};

/// Local device-flow transport, independent of the daemon and the Firemage API connection.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientOidc {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<firemage_wire::UpstreamProxy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca_cert: Option<std::path::PathBuf>,
}
