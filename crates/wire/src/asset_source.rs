use crate::{AssetSourceAuth, GitSourceOptions};
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileAssetGitImport {
    pub alias: String,
    pub url: String,
    pub connection: crate::OutboundConnection,
    #[serde(default)]
    pub auth: AssetSourceAuth,
    #[serde(default)]
    pub git: GitSourceOptions,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileAssetSourceUpdate {
    pub revision: u64,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    pub connection: crate::OutboundConnection,
    #[serde(default)]
    pub auth: AssetSourceAuth,
    #[serde(default)]
    pub git: Option<GitSourceOptions>,
    #[serde(default)]
    pub reset_host_key: bool,
}

pub type FileAssetSourceView = crate::ResourceSourceView;

impl FileAssetGitImport {
    pub fn validate(&self) -> anyhow::Result<()> {
        crate::ensure_asset_alias(&self.alias)?;
        self.connection.validate()?;
        self.auth.validate()?;
        self.git.validate()?;
        crate::validate_git_url(&self.url, &self.auth)
    }
}
