use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetRefreshPolicy {
    #[default]
    Cached,
    OnStart,
}
impl AssetRefreshPolicy {
    pub fn is_cached(&self) -> bool {
        *self == Self::Cached
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetInstallPolicy {
    #[default]
    EveryStart,
    Once,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetDirectoryMode {
    #[default]
    Replace,
    Overlay,
}
