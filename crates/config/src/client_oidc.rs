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

pub(crate) fn parse(value: &str) -> Result<ClientOidc, String> {
    let config: ClientOidc = toml::from_str(value).map_err(|_| {
        "client-oidc requires TOML proxy and ca_cert fields; use an empty table for Direct"
            .to_owned()
    })?;
    if let Some(proxy) = &config.proxy {
        proxy.validate().map_err(|error| error.to_string())?;
    }
    Ok(config)
}
