use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Updater {
    pub enabled: bool,
    pub manifest_url: String,
    pub artifact_url_template: String,
    pub releases_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public_key: Option<String>,
    pub outbound: crate::OidcOutbound,
}
impl Default for Updater {
    fn default() -> Self {
        Self {
            enabled: true,
            manifest_url: "https://github.com/3lpsy/firemage/releases/latest/download/update.json"
                .into(),
            artifact_url_template:
                "https://github.com/3lpsy/firemage/releases/download/v{version}/{artifact}".into(),
            releases_url: "https://github.com/3lpsy/firemage/releases".into(),
            public_key: None,
            outbound: crate::OidcOutbound {
                connection: crate::OutboundConnection::direct(),
                owner: None,
            },
        }
    }
}
impl Updater {
    pub fn key(&self) -> &str {
        self.public_key
            .as_deref()
            .unwrap_or(firemage_update::DEFAULT_PUBLIC_KEY)
            .trim()
    }
    pub fn validate(&self) -> anyhow::Result<()> {
        firemage_update::public_key(self.key())?;
        firemage_update::ensure_https(&self.manifest_url)?;
        firemage_update::ensure_https(&self.releases_url)?;
        anyhow::ensure!(
            self.artifact_url_template.contains("{artifact}"),
            "updater artifact template requires {{artifact}}"
        );
        firemage_update::artifact_url(
            &self.artifact_url_template,
            "1.0.0",
            "firemage-linux-v1.0.0-x86_64",
        )?;
        self.outbound.validate()?;
        Ok(())
    }
}
pub(crate) fn parse(value: &str) -> Result<Updater, String> {
    let config: Updater =
        toml::from_str(value).map_err(|_| "updater requires TOML fields".to_owned())?;
    config.validate().map_err(|error| error.to_string())?;
    Ok(config)
}
impl crate::Server {
    pub fn updater(&self) -> Updater {
        self.updater.clone().unwrap_or_default()
    }
}
