use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceSourceKind {
    Kernel,
    FileAsset,
}
impl ResourceSourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Kernel => "kernel",
            Self::FileAsset => "file_asset",
        }
    }
    pub fn ensure_id(self, id: &str) -> anyhow::Result<()> {
        match self {
            Self::Kernel => crate::ensure_kernel_name(id),
            Self::FileAsset => crate::ensure_asset_id(id),
        }
    }
}

/// Retained import settings. Signed URL queries stay private and never enter Debug output.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoteResourceSource {
    #[serde(default)]
    pub auth: crate::AssetSourceAuth,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<crate::GitSourceOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_commit: Option<String>,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    pub connection: crate::OutboundConnection,
}
impl RemoteResourceSource {
    pub fn validate(&self) -> anyhow::Result<()> {
        self.auth.validate()?;
        self.connection.validate()?;
        if let Some(git) = &self.git {
            firemage_errors::ensure_valid!(
                self.sha256.is_none(),
                "Git sources use commit pins instead of SHA-256"
            );
            git.validate()?;
            return crate::validate_git_url(&self.url, &self.auth);
        }
        firemage_errors::ensure_valid!(
            self.auth.ssh.is_none(),
            "SSH authentication requires a Git SSH source"
        );
        firemage_errors::ensure_valid!(self.url.len() <= 4096, "resource URL is too long");
        let url = url::Url::parse(&self.url)
            .map_err(|_| firemage_errors::invalid!("invalid resource URL"))?;
        firemage_errors::ensure_valid!(
            url.scheme() == "https"
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.fragment().is_none(),
            "resource URL must use HTTPS without credentials or fragment"
        );
        if let Some(hash) = &self.sha256 {
            firemage_errors::ensure_valid!(
                hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()),
                "invalid resource SHA-256 digest"
            );
        }
        Ok(())
    }
}
impl std::fmt::Debug for RemoteResourceSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteResourceSource")
            .field("connection", &self.connection)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResourceSourceView {
    #[serde(default)]
    pub source_kind: crate::AssetSourceKind,
    #[serde(default)]
    pub auth: crate::AssetSourceAuth,
    #[serde(default)]
    pub git: Option<crate::GitSourceOptions>,
    #[serde(default)]
    pub resolved_commit: Option<String>,
    #[serde(default)]
    pub observed_host_key: Option<crate::GitObservedHostKey>,
    pub revision: u64,
    pub url: String,
    pub sha256: Option<String>,
    pub connection: crate::OutboundConnection,
    pub effective_dns: crate::DestinationDns,
}
