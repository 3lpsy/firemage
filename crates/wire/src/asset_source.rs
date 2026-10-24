use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetSourceKind {
    #[default]
    Uploaded,
    Url,
    Git,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetSourceAuth {
    #[serde(default)]
    pub headers: BTreeMap<String, AssetHeaderValue>,
    #[serde(default)]
    pub basic: Option<AssetBasicAuth>,
    #[serde(default)]
    pub sigv4: Option<AssetSigv4Auth>,
    #[serde(default)]
    pub ssh: Option<AssetSshAuth>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetHeaderValue {
    pub secret: String,
    #[serde(default)]
    pub prefix: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetBasicAuth {
    pub username_secret: String,
    pub password_secret: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetSigv4Auth {
    pub region: String,
    pub service: String,
    pub access_key_secret: String,
    pub secret_key_secret: String,
    #[serde(default)]
    pub session_token_secret: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetSshAuth {
    pub username: String,
    pub private_key_secret: String,
    #[serde(default)]
    pub passphrase_secret: Option<String>,
    #[serde(default)]
    pub host_key: GitHostKeyPolicy,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum GitHostKeyPolicy {
    #[default]
    Tofu,
    KnownHosts {
        known_hosts: String,
    },
    Ignore,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GitReference {
    #[default]
    DefaultBranch,
    Branch {
        name: String,
    },
    Tag {
        name: String,
    },
    Commit {
        commit: String,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitSourceOptions {
    #[serde(default)]
    pub reference: GitReference,
    #[serde(default)]
    pub submodules: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitObservedHostKey {
    pub host: String,
    pub port: u16,
    pub fingerprint: String,
}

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
